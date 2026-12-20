#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Plan 274.16. Check the work queues and acceptance records, without running a compiler.

Usage: check-carina-wave.py ROOT [--inventory | --wave report.json [--release]]
Evidence references are SHA-256 digests of retained logs. Their contents and the
mapping from decisions to cases are reviewed separately by the integrator.
"""
import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

NAME = "check-carina-wave"
PLAN = "docs/plans/274.16-carina-all-examples-and-packages.md"
LANES = dict(parser=2, types=2, generics=2, sums=2, protocols=2, effects=2,
             ownership=2, concurrency=1, ffi=1, codegen=2, std=2, packages=1, differential=2)
PROOFS = ("positive", "negative", "emit", "link", "native", "mutation", "review", "differential")
CHECKS = ("targeted", "corpus", "guards", "review", "next_queue", "no_oracle")
STATES = ("unknown", "open", "partial", "accepted", "withdrawn")
OUTCOMES = ("blocked", "emit", "linked", "native", "expected_error")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(value, what, length=64):
    require(isinstance(value, str) and re.fullmatch(f"[0-9a-f]{{{length}}}", value)
            and value != "0" * length, what)


def number(n, what, minimum=0):
    require(type(n) is int and n >= minimum, what)


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "duplicate JSON key")
    return result


def policy(root):
    plan = (root / PLAN).read_text(encoding="utf-8")
    rows = re.findall(r"^\| (\w+) \| (\d+) \| ([^|\n]+) \| ([^|\n]+) \|$", plan, re.M)
    require(len(rows) == len(LANES) and {k: int(n) for k, n, _, _ in rows} == LANES,
            "missing or duplicated lane or changed allocation")
    for lane, _, first, second in rows:
        require(first.strip() and second.strip() and first.strip() != second.strip(), lane)
    for token in ("100×", "15–25", "GLM-5.4 low", "Selectel", "git bisect run",
                  "E_NOVAC_SUBSET", "--inventory", "--wave", "118 из 118", "18 из 18"):
        require(token in plan, f"plan lost {token}")
    return rows


def inventory(root):
    decisions = {}
    fingerprint = hashlib.sha256()
    chapters = sorted((root / "spec/decisions").glob("[0-9][0-9]-*.md"))
    require(set(range(1, 11)) <= {int(p.name[:2]) for p in chapters}, "missing chapter")
    for path in chapters:
        data = path.read_bytes().replace(b"\r\n", b"\n")
        fingerprint.update(path.name.encode() + b"\0" + data)
        fence = ""
        for line_no, line in enumerate(data.decode("utf-8-sig").splitlines(), 1):
            if fence:
                if re.fullmatch(r" {0,3}" + fence[0] + "{" + str(len(fence)) + r",}\s*", line):
                    fence = ""
                continue
            opening = re.match(r" {0,3}(`{3,}|~{3,})", line)
            if opening:
                fence = opening[1]
                continue
            if re.match(r"^#{1,6}\s+", line):
                for key in set(re.findall(r"\bD\d+\b", line)):
                    decisions.setdefault(key, []).append(f"{path.name}:{line_no}")
    require({"D216", "D228", "D229", "D230", "D242", "D429"} <= decisions.keys(),
            "decision inventory incomplete")
    return fingerprint.hexdigest(), decisions


def template(root):
    canon, decisions = inventory(root)
    return dict(canon=canon, matrix={key: dict(sources=locations, before="unknown",
                after="unknown", oracle="unknown", blocked=[], evidence={})
                for key, locations in sorted(decisions.items())},
                base="", candidate="", corpus="", seconds=0, reference=None,
                active=0, constraint="", tasks=[], checks=dict.fromkeys(CHECKS, ""),
                platforms={}, examples={}, packages={})


def programs(rows, minimum, group):
    require(isinstance(rows, dict) and len(rows) >= minimum, group + " incomplete")
    counts = [0, 0]
    native = [0, 0]
    emitted = [0, 0]
    rejected = [0, 0]
    for name, row in rows.items():
        require(name.strip(), "empty input")
        digest(row["input"], name)
        require(row["expected"] in ("native", "expected_error"), name)
        for i, stage in enumerate(("before", "after")):
            outcome = row[stage]
            require(outcome in OUTCOMES, f"{name}: unusable {outcome}")
            require(outcome == "blocked" or (outcome == "expected_error") ==
                    (row["expected"] == "expected_error"), f"{name}: contrary to canon")
            counts[i] += outcome == row["expected"]
            native[i] += outcome == "native"
            emitted[i] += outcome in ("emit", "linked", "native")
            rejected[i] += outcome == "expected_error"
        require(OUTCOMES.index(row["before"]) <= OUTCOMES.index(row["after"]),
                f"{name}: regression")
    return (f"{group} {counts[0]}->{counts[1]} (+{counts[1]-counts[0]}, left {len(rows)-counts[1]})"
            f" C {emitted[0]}->{emitted[1]} native {native[0]}->{native[1]}"
            f" correct errors {rejected[0]}->{rejected[1]}")


def check(report, canon, ids, release=False):
    require(isinstance(report["matrix"], dict), "missing matrix")
    require(report["canon"] == canon and set(report["matrix"]) == set(ids), "stale matrix")
    for key in ("base", "candidate"):
        digest(report[key], key, 40)
    require(report["base"] != report["candidate"], "same revision")
    digest(report["corpus"], "frozen corpus")
    number(report["seconds"], "elapsed seconds", 1)
    number(report["active"], "active workers", 1)
    require(report["active"] <= 25 and (report["active"] >= 15 or report["constraint"].strip()),
            "worker limit or missing constraint")
    for key in CHECKS:
        digest(report["checks"][key], key)
    require(report["platforms"] and set(report["platforms"]) <= {"linux", "windows"}, "platforms")
    if release:
        require(set(report["platforms"]) == {"linux", "windows"}, "missing release platform")
    for name, build in report["platforms"].items():
        for key in ("seed", "c", "repeat", "smoke", "archive_repeat"):
            digest(build[key], name + "." + key)
        require(build["c"] == build["repeat"] == build["archive_repeat"], name + " bootstrap drift")
    taken, areas = set(), set()
    authors = set()
    for task in report["tasks"]:
        require(task["lane"] in LANES and task["base"] == report["base"], "task lane/base")
        require(task["author"].strip() and task["reviewer"].strip() and
                task["author"].strip() != task["reviewer"].strip(), "independent review required")
        authors.add(task["author"].strip())
        for key in ("brief", "review", "targeted"):
            digest(task[key], key)
        require(task["scope"] and task["decisions"] and task["next"].strip(), "task queue")
        for path in task["scope"]:
            require(path.strip() and not Path(path).is_absolute() and ".." not in Path(path).parts
                    and path == Path(path).as_posix() and path not in areas, "overlapping task files")
            areas.add(path)
        taken.update(task["decisions"])
    require(len(authors) >= report["active"], "workers without tasks")
    require(taken and taken <= set(ids), "tasks must name decisions")
    summary = [programs(report["examples"], 118, "examples"), programs(report["packages"], 18, "packages")]
    keys = set(report["examples"]) | set(report["packages"])
    require(len(keys) == len(report["examples"]) + len(report["packages"]), "duplicate program")
    queue, gained, prior, remaining = [], 0, 0, 0
    for key, row in report["matrix"].items():
        a, b = row["before"], row["after"]
        require(a in STATES and b in STATES and row["oracle"] in
                ("unknown", "matches", "diverges", "absent"), key + " classification")
        require(isinstance(row["blocked"], list) and set(row["blocked"]) <= keys, key + " unknown program")
        if a == "accepted":
            prior += 1
            require(b == "accepted", key + " regression")
        if b == "withdrawn":
            digest(row["evidence"]["withdrawal"], key + " withdrawal")
        elif b == "accepted":
            require(not row["blocked"] and row["oracle"] != "unknown", key + " incomplete")
            for proof in PROOFS:
                digest(row["evidence"][proof], key + "." + proof)
            if a != b:
                require(key in taken, key + " outside reviewed batch")
                gained += 1
        else:
            remaining += 1
            queue.append((-len(set(row["blocked"])), key))
    rate = gained * 3600 / report["seconds"]
    factor = "unmeasured"
    ref = report["reference"]
    if ref is not None:
        require(ref["corpus"] == report["corpus"] and ref["canon"] == canon, "incomparable window")
        number(ref["seconds"], "reference duration", 1)
        number(ref["gained"], "reference gain", 1)
        digest(ref["log"], "reference measurements")
        factor = f"{rate * ref['seconds'] / (3600 * ref['gained']):.3f}x"
    summary.append(f"decisions {prior}->{prior+gained} (+{gained}, left {remaining}), "
                   f"{rate:.3f}/h, speed {factor}, target 100x")
    summary.append("priority " + " ".join(f"{key}({-n})" for n, key in sorted(queue) if n))
    return " | ".join(summary)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--inventory", action="store_true")
    modes.add_argument("--wave", type=Path)
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    if args.release and not args.wave:
        parser.error("--release requires --wave FILE")
    root = args.root
    policy(root)
    model = template(root)
    if args.inventory:
        print(json.dumps(model, indent=2))
        return
    import runpy
    tests = root / "scripts/guards/selftest/test-check-carina-wave.py"
    runpy.run_path(str(tests))["exercise"](check)
    reports = [args.wave] if args.wave else sorted((root / "docs/plans/carina-waves").glob("*.json"))
    for path in reports:
        data = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique)
        print(path, check(data, model["canon"], model["matrix"], args.release))
    print(f"{NAME} ok: {len(model['matrix'])} decision IDs, {sum(LANES.values())} slots, "
          f"{len(reports)} reports checked")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, AttributeError, OSError, OverflowError) as error:
        sys.exit(f"{NAME} FAIL: {error}")
