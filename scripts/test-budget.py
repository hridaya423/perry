#!/usr/bin/env python3
"""Fail a test run when a test takes longer than its budget.

Every test gets BUDGET seconds. A slower one needs a line in test-slow-allowed.txt
with its own limit and the reason it can't be made faster.

Usage: test-budget.py [--over FILE] LOG...
--over writes "suite-log-name Class.test" for each slow test, so test-all.sh can run it again alone.
"""
import pathlib
import re
import sys

BUDGET = 1.5
ALLOWED = pathlib.Path(__file__).with_name("test-slow-allowed.txt")
# Serial runs print "-[Module.Class test]", parallel runs print "Class.test()".
SERIAL = re.compile(r"Test Case '-\[(?:\w+\.)?(\w+) (\w+)\]' (?:passed|failed) \(([\d.]+) seconds\)")
PARALLEL = re.compile(r"Test case '(\w+)\.(\w+)\(\)' (?:passed|failed) on .*\(([\d.]+) seconds\)")


def allowed():
    limits = {}
    for line in ALLOWED.read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            name, limit, reason = line.split(None, 2)
            limits[name] = float(limit)
    return limits


def main(arguments):
    over = None
    if arguments[:1] == ["--over"]:
        over, arguments = pathlib.Path(arguments[1]), arguments[2:]
    logs, limits, slow, sources, timed = arguments, allowed(), {}, {}, 0
    for log in logs:
        path = pathlib.Path(log)
        text = path.read_text(errors="replace") if path.exists() else ""
        found = SERIAL.findall(text) + PARALLEL.findall(text)
        if not found:
            print(f"test-budget: no test times in {log}, so the budget can't be checked")
            timed = -len(logs)
        timed += len(found)
        for suite, test, seconds in found:
            name = f"{suite}.{test}"
            if float(seconds) > limits.get(name, BUDGET):
                slow[name] = max(float(seconds), slow.get(name, 0))
                sources[name] = path.stem
    for name, seconds in sorted(slow.items(), key=lambda item: -item[1]):
        print(f"test-budget: {name} took {seconds:.2f}s, over its {limits.get(name, BUDGET)}s")
    if slow:
        if over:
            over.write_text("".join(f"{sources[name]} {name}\n" for name in slow))
        else:
            print(f"test-budget: make it faster, or list it in scripts/{ALLOWED.name} with the reason")
    if slow or timed <= 0:
        return 1
    print(f"test-budget: {timed} test times within {BUDGET}s or their listed limit")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
