#!/usr/bin/env python3
"""Write the README's component and tier counts from the library itself (gsim-core#248).

The README used to type these numbers by hand. They were right on the day they were written and
wrong within weeks (78 components against 82, then 84), because adding a component never made the
README go red. Now the paragraph between the `generated:tier-counts` markers in README.md is
written from crates/gsim-core/data/component-library.json, and `--check` fails when the committed
paragraph differs from what the library says.

    python3 scripts/gen-readme-numbers.py           # rewrite README.md
    python3 scripts/gen-readme-numbers.py --check   # exit 1, with a diff, when it is stale

Only the text between the markers is written. A missing library, a missing marker, or a library
with no component is a failure in both modes: a check that could not read its source has not
agreed with it.
"""

import difflib
import json
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIBRARY = ROOT / "crates/gsim-core/data/component-library.json"
README = ROOT / "README.md"
BEGIN = "<!-- generated:tier-counts (scripts/gen-readme-numbers.py) - do not edit by hand -->"
END = "<!-- /generated:tier-counts -->"
WORDS = {1: "one", 2: "two", 3: "three", 4: "four", 5: "five", 6: "six"}


def word(n: int) -> str:
    return WORDS.get(n, str(n))


def paragraph(components: list) -> str:
    tiers = Counter()
    offered = Counter()
    for component in components:
        names = [f["tier"] for f in component.get("fidelities", [])]
        offered[len(names)] += 1
        tiers.update(names)
    # Most-used first; ties by name, so the order never depends on the file's.
    in_use = sorted(tiers.items(), key=lambda kv: (-kv[1], kv[0]))
    listed = [f"`{name}` ({count})" for name, count in in_use]
    tier_list = ", ".join(listed[:-1]) + " and " + listed[-1] if len(listed) > 1 else listed[0]
    by_count = []
    for n in sorted(offered):
        count = offered[n]
        verb = "offers" if count == 1 else "offer"
        noun = "tier" if n == 1 else "tiers"
        by_count.append(f"{count} {verb} {word(n)} {noun}")
    offers = ", ".join(by_count[:-1]) + " and " + by_count[-1] if len(by_count) > 1 else by_count[0]
    return (
        f"The library holds {len(components)} components, and {word(len(tiers))} tiers are in use "
        f"across them: {tier_list}. Of the components, {offers}."
    )


def main() -> int:
    check = sys.argv[1:] == ["--check"]
    if sys.argv[1:] not in ([], ["--check"]):
        print("usage: gen-readme-numbers.py [--check]", file=sys.stderr)
        return 2
    if not LIBRARY.is_file():
        print(f"✗ {LIBRARY.relative_to(ROOT)} does not exist, so there is nothing to count")
        return 1
    components = json.loads(LIBRARY.read_text(encoding="utf-8")).get("components", [])
    if not components:
        print(f"✗ {LIBRARY.relative_to(ROOT)} lists no component, so nothing was counted")
        return 1

    text = README.read_text(encoding="utf-8")
    if text.count(BEGIN) != 1 or text.count(END) != 1 or text.index(BEGIN) > text.index(END):
        print(f"✗ README.md must hold exactly one pair of markers:\n  {BEGIN}\n  {END}")
        return 1
    head, rest = text.split(BEGIN, 1)
    current, tail = rest.split(END, 1)
    wanted = "\n" + paragraph(components) + "\n"
    if current == wanted:
        print("README.md's counts are the library's.")
        return 0
    if check:
        print("✗ README.md's component and tier counts are not the library's:")
        for line in difflib.unified_diff(
            current.strip("\n").splitlines(), wanted.strip("\n").splitlines(),
            "README.md", "component-library.json", lineterm="",
        ):
            print("    " + line)
        print("  hint: run python3 scripts/gen-readme-numbers.py and commit README.md")
        return 1
    README.write_text(head + BEGIN + wanted + END + tail, encoding="utf-8")
    print("README.md rewritten from the library.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
