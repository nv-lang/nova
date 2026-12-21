#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Compare frozen and current examples with a single standalone Carina binary."""
import argparse
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

BASE = "fee63886542d13c612a16716538d876f206766d4"
ROOT = Path(__file__).resolve().parents[2]
D78 = "E_D78_MODULE_PATH_MISMATCH"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def classify(run, row, path):
    if run.stderr:
        return "error"
    if run.returncode == 0:
        return "C" if run.stdout.startswith(b"/* nova-effect-count:") else "error"
    if run.returncode != 1:
        return "error"
    try:
        errors = [json.loads(line) for line in run.stdout.splitlines()]
        if not errors or any(e["severity"] != "error" for e in errors):
            return "error"
        if not any(e["code"] == D78 for e in errors):
            return "reject"
        e = errors[0]
        m = re.search(rb"(?m)^module[ \t]+([\w.]+)", path.read_bytes())
        pos = e["primary"]
        if (len(errors) == 1 and m and m[1].decode() == row["module"]
                and (pos["start"], pos["end"]) == m.span(1)
                and Path(pos["file"]).resolve() == path
                and f'`module {row["expected"]}`' in e["message"]):
            return "D78"
        return "unexpected-D78"
    except (ValueError, KeyError, TypeError):
        return "error"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    compiler = args.compiler.resolve(strict=True)
    out = args.out.resolve()
    out.mkdir(parents=True)
    old = out / "original"
    archive = subprocess.check_output(["git", "archive", BASE, "examples", "nova.toml"], cwd=ROOT)
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(old, filter="data")
    with Path(__file__).with_name("carina-examples-118.tsv").open() as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    if ([r["key"] for r in rows] != [f"L{i:03}" for i in range(1, 119)]
            or len({r["path"] for r in rows}) != 118):
        raise SystemExit("invalid corpus")
    for row in rows:
        if digest(old / row["path"]) != row["sha256"]:
            raise SystemExit("original mismatch " + row["key"])
    env = dict(os.environ, NOVA_STD_PATH=str(ROOT / "std/src"), NOVA_MAXPROCS="1")
    env.pop("NOVAC_SELF_PATH", None)
    print("compiler", digest(compiler), flush=True)

    def pair(row):
        key = row["key"]
        result = []
        for label, root in (("original", old), ("current", ROOT)):
            path = root / row["path"]
            try:
                run = subprocess.run([compiler, "emit", path], cwd=root, env=env,
                                     capture_output=True, timeout=90)
                status = classify(run, row, path)
                suffix = ".c" if status == "C" else ".log"
                (out / (key + "-" + label + suffix)).write_bytes(run.stdout + run.stderr)
            except subprocess.TimeoutExpired:
                status = "timeout"
            result.append(status)
        a, b = result
        baseline = row["baseline"]
        bad = (a not in ("C", "D78", "reject") or b not in ("C", "reject")
               or (baseline == "D78") != (a == "D78")
               or (row["modern"] == "C" and b != "C")
               or (baseline == "C" and a != "C") or (a == "C" and b != "C"))
        return key, row["path"], row["sha256"], digest(path), a, b, int(bad)

    counts = [Counter(), Counter()]
    failed = []
    with (out / "results.tsv").open("w") as f, ThreadPoolExecutor(2) as pool:
        writer = csv.writer(f, delimiter="\t", lineterminator="\n")
        writer.writerow("key path original_sha current_sha original current regression".split())
        for record in pool.map(pair, rows):
            writer.writerow(record)
            f.flush()
            for count, value in zip(counts, record[4:6]):
                count[value] += 1
            if record[-1]:
                failed.append(record[0])
    print("original", dict(counts[0]), "current", dict(counts[1]), "failed", failed)
    return int(bool(failed))


if __name__ == "__main__":
    raise SystemExit(main())
