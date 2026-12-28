#!/usr/bin/env python3
"""Runs one part of the test suite, so that CI can share it between machines.

    python3 tools/test_part.py 2/4 --no-fail-fast    run the second of four parts
    python3 tools/test_part.py --check               show the parts of 1 to 8 machines

Each part compiles its own test programs only. A new file in tests/ joins a part by itself.
"""

import pathlib
import subprocess
import sys

# Seconds that the longest test programs take in CI. Every other one counts as OTHER,
# which is mostly the time to compile it. A wrong number makes a part longer, no more.
OTHER = 8
SECONDS = {
    "native": 170,
    "session": 150,
    "args_codec": 85,
    "native_parts": 75,
    "kesplot": 55,
    "kesdas_sql": 50,
    "sql": 50,
    "kesdas": 50,
    "numeric_types": 45,
    "kesdas_index": 40,
    "kesnet": 40,
    "http": 40,
    "library_proofs": 35,
    "markdown": 30,
    "ownership": 30,
    "json_codec": 30,
    "review2_features": 25,
    "mcp": 25,
    "signin_example": 25,
    "manual": 25,
    "objects": 25,
    "cli": 25,
    "release_followups": 25,
    "contracts": 20,
    "typed_rows": 20,
}


def split(names, count):
    """The names in `count` groups of similar length: the longest first, each to the shortest group."""
    groups = [[] for _ in range(count)]
    totals = [0] * count
    for name in sorted(names, key=lambda n: (-SECONDS.get(n, OTHER), n)):
        place = totals.index(min(totals))
        groups[place].append(name)
        totals[place] += SECONDS.get(name, OTHER) + OTHER
    return groups, totals


def main():
    root = pathlib.Path(__file__).resolve().parent.parent
    names = [path.stem for path in (root / "tests").glob("*.rs")]
    unknown = sorted(set(SECONDS) - set(names))
    if unknown:
        sys.exit(f"tools/test_part.py names tests that do not exist: {', '.join(unknown)}")
    if sys.argv[1:] == ["--check"]:
        for count in range(1, 9):
            groups, totals = split(names, count)
            assert sorted(sum(groups, [])) == sorted(names)
            print(count, [len(group) for group in groups], totals)
        return
    part, count = map(int, sys.argv[1].split("/"))
    if not 1 <= part <= count:
        sys.exit(f"There is no part {part} of {count}.")
    groups, _ = split(names, count)
    targets = [word for name in sorted(groups[part - 1]) for word in ("--test", name)]
    if part == 1:
        targets += ["--lib", "--bins"]
    commands = [["cargo", "test", *sys.argv[2:], *targets]]
    if part == 1:
        commands.append(["cargo", "test", *sys.argv[2:], "--doc"])
    failed = False
    for command in commands:
        print(" ".join(command), flush=True)
        failed |= subprocess.run(command, cwd=root).returncode != 0
    sys.exit(failed)


if __name__ == "__main__":
    main()
