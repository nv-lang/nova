#!/usr/bin/env python3
"""Detect #per_thread and #same_thread in Nova sources during the E5 rollout.

Keep this check until both the compiler and scheduler have passed acceptance
under docs/plans/279-mn-safety-via-effects.md. Walk .nv files outside .git,
ignoring comments, quoted text and longer attribute names.

Run python3 scripts/guards/check-per-thread-needs-samethread.py [root]
or pass --self-test for a scanner check. Exit 0 means no matches, 1 reports
the offending locations and 2 means the scan failed or found no sources.
"""
import argparse
import os
from pathlib import Path
import re
import sys
import tempfile

MESSAGE = "условие входа Э5 наступило, этап отложенным быть перестал"
TOKEN = re.compile(
    rb"""//[^\n]*|"(?:\\.|[^"\\])*"|`(?:\\.|[^`\\])*`|'(?:\\.|[^'\\\n])'"""
    rb"""|#\s*(?P<attr>per_thread|same_thread)\b""", re.S
)


def fail(error):
    raise error


def scan(root):
    count = 0
    hits = []
    for directory, dirs, files in os.walk(root, onerror=fail):
        dirs[:] = [d for d in dirs if d != ".git"]
        for filename in files:
            if not filename.endswith(".nv"):
                continue
            path = Path(directory) / filename
            data = path.read_bytes()
            count += 1
            if b"per_thread" not in data and b"same_thread" not in data:
                continue
            for match in TOKEN.finditer(data):
                if match["attr"]:
                    line = data.count(b"\n", 0, match.start()) + 1
                    hits.append((str(path.relative_to(root)), line, match["attr"].decode()))
    if not count:
        raise ValueError(f"{root}: no .nv sources")
    return count, sorted(hits)


def self_test():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        path = root / "new" / "probe.nv"
        path.parent.mkdir()
        clean = b'// #per_thread\n"#same_thread" `#per_thread` #same_thread_extra\n'
        for attr in ("per_thread", "same_thread"):
            path.write_bytes(clean + b"#" + attr.encode())
            if scan(root) != (1, [(str(path.relative_to(root)), 3, attr)]):
                raise ValueError(f"missed #{attr} or incorrect location")
            path.write_bytes(clean)
            if scan(root) != (1, []):
                raise ValueError("false positive after removing attribute")
    print("PASS E5 self-test")


def main():
    sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", nargs="?", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    try:
        if args.self_test:
            self_test()
            return 0
        count, hits = scan(args.root)
    except (OSError, ValueError) as error:
        print(f"ERROR E5: {error}", file=sys.stderr)
        return 2
    if hits:
        print(MESSAGE, file=sys.stderr)
        for path, line, attr in hits:
            print(f"{path}:{line}: #{attr}", file=sys.stderr)
        return 1
    print(f"check-per-thread-needs-samethread ok: scanned {count} .nv files, no #per_thread or #same_thread")
    return 0


if __name__ == "__main__":
    sys.exit(main())
