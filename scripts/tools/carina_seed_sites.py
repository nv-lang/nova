# SPDX-License-Identifier: MIT OR Apache-2.0
"""Expand D468 only for the public 0.2.4 seed (registry #2565).

Stage one accepts explicit CallerLoc records but crashes on omitted ones.
All later stages compile the original sources. Remove this adapter when
the minimum public seed implements default argument substitution.
"""
from pathlib import Path
import re
import shutil


def seed_sources(repo: Path, work: Path) -> Path:
    dest = work / "seed-input" / "novac" / "src"
    shutil.copytree(repo / "novac/src", dest)
    diag = dest / "diag/diag.nv"
    signature = "fn ice(msg str, loc CallerLoc = caller_loc())"
    text = diag.read_text(encoding="utf-8")
    if text.count(signature) != 1:
        raise ValueError("Unexpected D468 diagnostic signature")
    diag.write_text(text.replace(signature, "fn ice(msg str, loc CallerLoc)"), encoding="utf-8")
    call = re.compile(r'\bice\(("(?:[^"\\]|\\.)*")\)')
    opening = re.compile(r'\bice\("')
    for source in dest.rglob("*.nv"):
        if source.name.endswith("_test.nv"):
            continue
        path = source.relative_to(dest.parent.parent).as_posix()
        lines = source.read_bytes().decode("utf-8").split("\n")
        for i, line in enumerate(lines):
            if line.lstrip().startswith("//") or not opening.search(line):
                continue
            site = f'CallerLoc {{ file: "{path}", line: {i + 1} }}'
            lines[i], count = call.subn(lambda m: f'ice({m[1]}, {site})', line)
            if count != len(opening.findall(line)):
                raise ValueError(f"Unrecognized ice call at {path}:{i + 1}")
        source.write_bytes("\n".join(lines).encode("utf-8"))
    return dest
