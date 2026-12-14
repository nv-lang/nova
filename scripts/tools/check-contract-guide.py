#!/usr/bin/env python3
"""Check the published Nova contract examples with a Z3-enabled Oracle."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile


BLOCK = re.compile(
    r"(?:^<!-- contract-(example|context): ([\w-]+) -->\n\n)?"
    r"^```nova\n(.*?)^```[ \t]*$",
    re.MULTILINE | re.DOTALL,
)
EXPECTED_ERROR = re.compile(r"^// EXPECT_COMPILE_ERROR (.+)$", re.MULTILINE)
GUIDE = Path(__file__).resolve().parents[2] / "docs" / "guide"


def examples(path):
    body = path.read_text(encoding="utf-8")
    blocks = list(BLOCK.finditer(body))
    if not blocks or sum(bool(block[1]) for block in blocks) != len(
        re.findall(r"^<!-- contract-(?:example|context):", body, re.MULTILINE)
    ):
        raise ValueError(f"{path.name}: missing blocks or misplaced example metadata")
    return [block.groups(default="") for block in blocks]


def check(args):
    blocks = examples(GUIDE / "contracts.md")
    if blocks != examples(GUIDE / "contracts.ru.md"):
        raise ValueError("contract examples differ between the English and Russian guides")

    env = dict(os.environ, NOVA_SMT_BACKEND="z3")
    sources = {}
    failed = 0
    with tempfile.TemporaryDirectory(prefix="contract-guide-", dir=args.scratch.resolve()) as work:
        for index, (role, name, code) in enumerate(blocks, 1):
            if role == "example":
                if name in sources:
                    raise ValueError(f"duplicate example name: {name}")
                sources[name] = code
            if role == "context" and name not in sources:
                raise ValueError(f"example {index}: missing preceding context {name!r}")

            directory = Path(work) / f"{index:02}"
            directory.mkdir()
            source = directory / "example.nv"
            context = sources[name] + "\n" if role == "context" else ""
            source.write_text(context + code, encoding="utf-8")
            expected = EXPECTED_ERROR.search(code)
            result = subprocess.run(
                [str(args.nova), "check", "--jobs", "1", "--verify", str(source)],
                env=env, cwd=args.oracle_source, text=True, errors="replace",
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False,
                timeout=60,
            )
            if "falling back to trivial backend" in result.stdout.lower():
                raise ValueError("use an Oracle built with --features z3-backend")
            passed = result.returncode == 0
            if expected:
                passed = result.returncode == 1 and any(
                    "error:" in line and expected[1] in line
                    for line in result.stdout.splitlines()
                )
            if passed:
                print(f"PASS {index:02}" + (" (expected diagnostic)" if expected else ""), flush=True)
            else:
                failed += 1
                print(f"FAIL {index:02} (exit {result.returncode})\n{result.stdout}", flush=True)

    print(f"Contract guide: {len(blocks) - failed}/{len(blocks)} matched expectations")
    return bool(failed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--nova", type=lambda path: Path(path).resolve(), required=True)
    parser.add_argument("--oracle-source", type=Path, required=True)
    parser.add_argument("--scratch", type=Path, required=True, help="existing session scratch directory")
    args = parser.parse_args()
    try:
        return check(args)
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"check-contract-guide: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
