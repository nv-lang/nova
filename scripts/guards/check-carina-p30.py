#!/usr/bin/env python3
"""Check raw, English, uncolored Clang stderr from one invocation per P30 log.

Plan: docs/plans/274-novac-self-hosted-compiler.md (P30), release plan 295.
Pass the bootstrap artifacts directory and the directory containing the seven
LOGS below. An existing empty stderr file represents a quiet invocation.
The caller supplies complete, unsuppressed captures of successful invocations.

With no --exceptions file, every invocation must be quiet. The optional JSON
object has c1_sha256 and entries. Each entry has log, line, column, message
(the complete text after "warning: ", including the Clang option), reason,
owner, registry (a pinned Nova registry line), and expires (YYYY-MM-DD,
first invalid day in UTC). Each entry applies to one warning in one C1 log.
"""

import argparse
from datetime import date, datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import sys


SEED = {
    "url": "https://github.com/nv-lang/nova/releases/download/carina-seed-v0.2.4.1/"
           "carina-4eb1e1bcc-linux-x86_64-b2.tar.gz",
    "revision": "4eb1e1bcc40d76ddd2937cd7146360de795f4993",
    "archive_sha256": "c615d5fd5932e5f7badbadb2f47916b920d5d4c2d0226bc56786960e1e6407c0",
    "exe_sha256": "0f95d6eeacb548a1133fca7cf83b428bae16601e79e8b06328e9dc61bc6df0a8",
}
LOGS = {
    "p30-C1.c.log": "C1.c",
    "p30-link-b1.log": "C1.c",
    "p30-C2.c.log": "C2.c",
    "p30-link-b2.log": "C2.c",
    "p30-C3.c.log": "C3.c",
    "p30-smoke.c.log": "smoke.c",
    "p30-link-smoke.log": "smoke.c",
}
DIAGNOSTIC = re.compile(r"(.+):([1-9][0-9]*):([1-9][0-9]*): (warning|note): (.+)")
EXCERPT = re.compile(r" *(?:[0-9]+ )?\|.*")
SUMMARY = re.compile(r"([1-9][0-9]*) warnings? generated\.")


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key {key!r}")
        result[key] = value
    return result


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_artifacts(built):
    receipt = read_json(built / "receipt.json")
    if receipt["schema"] != 1 or receipt["seed"] != SEED:
        raise ValueError("receipt does not identify the pinned Carina 0.2.4.1 seed")
    hashes = receipt["artifacts"]
    if hashes["seed"] != SEED["exe_sha256"] or sha256(built / "seed") != SEED["exe_sha256"]:
        raise ValueError("seed executable does not match the Carina 0.2.4.1 pin")
    for source in dict.fromkeys(LOGS.values()):
        if sha256(built / source) != hashes[source]:
            raise ValueError(f"{source} does not match the bootstrap receipt")
    return hashes


def read_exceptions(path, c1_hash, today):
    if path is None:
        return set()
    policy = read_json(path)
    if set(policy) != {"c1_sha256", "entries"} or policy["c1_sha256"] != c1_hash:
        raise ValueError("exceptions do not match the exact C1.c artifact")
    if not isinstance(policy["entries"], list):
        raise ValueError("entries must be a list")
    exceptions = set()
    fields = {"log", "line", "column", "message", "reason", "owner", "registry", "expires"}
    for entry in policy["entries"]:
        if not isinstance(entry, dict) or set(entry) != fields:
            raise ValueError("invalid exception fields")
        for field in fields - {"line", "column"}:
            value = entry[field]
            if not isinstance(value, str) or not value.strip() or len(value.splitlines()) != 1:
                raise ValueError(f"invalid exception {field}")
        for field in ("line", "column"):
            if type(entry[field]) is not int or entry[field] <= 0:
                raise ValueError(f"invalid exception {field}")
        if LOGS.get(entry["log"]) != "C1.c":
            raise ValueError("exceptions are limited to C1 logs")
        if not re.fullmatch(
            r"https://github\.com/nv-lang/nova/blob/[0-9a-f]{40}/docs/plans/"
            r"221\.1-bug-sweep\.md#L[1-9][0-9]*", entry["registry"]
        ):
            raise ValueError("registry must identify a pinned Nova registry line")
        if entry["owner"] != "Carina team":
            raise ValueError("C1 exception owner must be Carina team")
        expiry = date.fromisoformat(entry["expires"])
        if expiry > date(2027, 2, 1):
            raise ValueError("C1 exception exceeds the approved January 2027 window")
        if expiry.isoformat() != entry["expires"] or expiry <= today:
            raise ValueError(f"expired or invalid exception date: {entry['expires']}")
        key = (entry["log"], entry["line"], entry["column"], entry["message"])
        if key in exceptions:
            raise ValueError(f"duplicate exception: {key}")
        exceptions.add(key)
    return exceptions


def read_warnings(log, source):
    warnings = set()
    summary = None
    for log_line, text in enumerate(log.read_text(encoding="utf-8").splitlines(), 1):
        try:
            if summary is not None:
                raise ValueError("unexpected content after Clang summary")
            diagnostic = DIAGNOSTIC.fullmatch(text)
            if diagnostic:
                file, line, column, kind, message = diagnostic.groups()
                if kind == "note":
                    if not warnings:
                        raise ValueError("Clang note without a preceding warning")
                    continue
                if file not in {source.name, str(source.resolve())}:
                    raise ValueError(f"warning from unexpected source: {file}")
                key = (log.name, int(line), int(column), message)
                if key in warnings:
                    raise ValueError(f"duplicate warning: {key}")
                warnings.add(key)
                continue
            total = SUMMARY.fullmatch(text)
            if total:
                summary = int(total[1])
            elif not warnings or not EXCERPT.fullmatch(text):
                raise ValueError(f"unrecognized Clang output: {text}")
        except ValueError as exc:
            raise ValueError(f"{log.name}:{log_line}: {exc}") from exc
    if len(warnings) != (summary or 0):
        raise ValueError(f"{log.name}: missing or inconsistent Clang warning summary")
    return warnings


def check(built, logs, exceptions_path, today):
    hashes = verify_artifacts(built)
    approved = read_exceptions(exceptions_path, hashes["C1.c"], today)
    problems = []
    observed = set()
    for name, source in LOGS.items():
        try:
            warnings = read_warnings(logs / name, built / source)
            if sha256(logs / name) != hashes.get(name):
                raise ValueError("diagnostic log does not match the bootstrap receipt")
        except (OSError, ValueError) as exc:
            problems.append(f"{name}: {exc}")
            continue
        observed.update(warnings)
        unexpected = sorted(warnings - approved)
        if unexpected:
            problems.append(f"{name}: {len(unexpected)} unapproved warnings")
            for _, line, column, message in unexpected:
                problems.append(f"  {source}:{line}:{column}: warning: {message}")
    for name, line, column, message in sorted(approved - observed):
        problems.append(f"{name}: stale exception at {line}:{column}: {message}")
    return problems


def main():
    sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--built", required=True, type=Path)
    parser.add_argument("--logs", required=True, type=Path)
    parser.add_argument("--exceptions", type=Path)
    args = parser.parse_args()
    try:
        problems = check(args.built, args.logs, args.exceptions, datetime.now(timezone.utc).date())
    except (OSError, ValueError, KeyError, TypeError) as exc:
        problems = [str(exc)]
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    print("check-carina-p30 ok: seven Clang logs verified against the bootstrap receipt and warning policy")
    return 0


if __name__ == "__main__":
    sys.exit(main())
