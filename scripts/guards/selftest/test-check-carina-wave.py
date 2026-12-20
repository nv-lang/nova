#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A synthetic acceptance record and independent single-fault mutations."""
from copy import deepcopy
from pathlib import Path
import runpy


def exercise(check):
    sha = "a" * 64
    base = "b" * 40
    checks = dict.fromkeys(("targeted", "corpus", "guards", "review", "next_queue", "no_oracle"), sha)
    evidence = dict.fromkeys(("positive", "negative", "emit", "link", "native", "mutation",
                              "review", "differential"), sha)
    matrix = {
        "D1": dict(before="partial", after="accepted", oracle="matches", blocked=[], evidence=evidence),
        "D2": dict(before="accepted", after="accepted", oracle="diverges", blocked=[], evidence=evidence.copy()),
        "D3": dict(before="open", after="partial", oracle="unknown", blocked=["P0", "L1"], evidence={}),
    }
    task = dict(lane="effects", base=base, author="a", reviewer="b", brief=sha, review=sha,
                targeted=sha, scope=["novac/src/a.nv"], decisions=["D1"], next="check dispatch")
    build = dict(seed=sha, c=sha, repeat=sha, archive_repeat=sha, smoke=sha)
    report = dict(canon=sha, matrix=matrix, base=base, candidate="c"*40, corpus=sha, seconds=36,
                  reference=dict(canon=sha, corpus=sha, seconds=3600, gained=1, log=sha),
                  active=1, constraint="only one independent change", tasks=[task], checks=checks, platforms={"linux": build},
                  examples={f"L{i}": dict(input=sha, before="native", after="native", expected="native")
                            for i in range(118)},
                  packages={f"P{i}": dict(input=sha, before="blocked", after="blocked", expected="native")
                            for i in range(18)})
    report["examples"]["L1"].update(before="blocked", after="emit")
    report["examples"]["L2"].update(before="blocked", after="expected_error", expected="expected_error")

    def verify(data):
        return check(data, sha, matrix)

    result = verify(report)
    for expected in ("100.000x", "D3(2)", "examples 116->117", "decisions 1->2"):
        if expected not in result:
            raise ValueError(f"selftest wrong measurement: {result}")
    if "unmeasured" not in verify(dict(report, reference=None)):
        raise ValueError("selftest fabricated speed")
    faults = [
        ("matrix", {}), ("matrix.D2.after", "partial"), ("matrix.D1.oracle", "unknown"),
        ("matrix.D1.evidence.native", ""), ("matrix.D1.evidence.mutation", ""),
        ("matrix.D1.evidence.negative", ""), ("matrix.D1.blocked", ["P0"]),
        ("checks.no_oracle", ""), ("checks.next_queue", ""), ("seconds", 0),
        ("platforms.linux.repeat", "f"*64), ("platforms.linux.archive_repeat", ""),
        ("platforms", {}), ("tasks", []), ("tasks", [task, task]), ("active", 26), ("active", 2), ("constraint", ""),
        ("tasks", [dict(task, reviewer="a")]), ("tasks", [dict(task, base="c"*40)]),
        ("tasks", [dict(task, next="")]), ("examples.L0.after", "emit"), ("packages", {}),
        ("examples.L0.after", "ice"), ("examples.L2.after", "native"),
        ("reference.gained", 0), ("reference.corpus", "c"*64), ("reference.canon", ""),
    ]
    for field, value in faults:
        mutant = deepcopy(report)
        target = mutant
        *parents, key = field.split(".")
        for parent in parents:
            target = target[parent]
        target[key] = value
        try:
            verify(mutant)
        except ValueError:
            continue
        raise ValueError(f"selftest accepted invalid {field}")
    check(dict(report, platforms={"linux": build, "windows": build}), sha, matrix, True)
    try:
        check(report, sha, matrix, True)
    except ValueError:
        return len(faults) + 1
    raise ValueError("selftest accepted missing release platform")


if __name__ == "__main__":
    guard = runpy.run_path(str(Path(__file__).resolve().parents[1] / "check-carina-wave.py"))
    print(f"check-carina-wave selftest ok: {exercise(guard['check'])} faults rejected")
