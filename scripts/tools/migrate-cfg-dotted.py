#!/usr/bin/env python3
"""Rewrite the pre-0.1.18 `#cfg` notation to the dotted one (plan 42.18, phase 3.1).

D99 replaced `target_os = "linux"` with `os.linux` and `feature = "tls"`
with `feature.tls`. The old notation is no longer valid; this tool moves
sources across.

    python3 scripts/tools/migrate-cfg-dotted.py PATH [PATH ...]          # preview
    python3 scripts/tools/migrate-cfg-dotted.py --write PATH [PATH ...]  # apply
    python3 scripts/tools/migrate-cfg-dotted.py --check PATH [PATH ...]  # audit

Each PATH is a `.nv` file; with `-r` a directory is read recursively.

What is preserved: everything outside the rewritten atoms. The tool walks
the file character by character, skipping strings and comments, finds
`#cfg(` in code and balances its parentheses before looking inside. Inside
the attribute only the atom `key = "value"` is replaced, by its own span;
whitespace, newlines, comments, grouping and negations around it stay as
they were. A file with CRLF endings keeps them.

An unknown case -- a `target_os` or `feature` atom the tool cannot map, a
key it does not know, an unbalanced attribute -- is reported with its path,
line and column. Nothing is written in that run, in any file.

Exit codes: 0 nothing left to do (or written); 1 unknown case; 2 with
`--check`: an old atom remains; 3 wrong usage, a missing path or no files.
"""
from __future__ import annotations

import argparse
import difflib
import re
import sys
from dataclasses import dataclass
from pathlib import Path

OS_NAMES = frozenset({"windows", "linux", "macos", "unix", "posix"})
IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*\Z")
# Keywords lex as their own token kinds, so a feature named like one cannot
# be written as `feature.<name>` and keeps its quotes: `feature."if"`.
KEYWORDS = frozenset(
    """module import export external extern fn type effect alias let const mut
    consume ref ro readonly unsafe uninit safe priv pub if else match for while
    loop in return break continue test true false with throw as is spawn
    supervised parallel detach blocking protocol interrupt forbid realtime defer
    errdefer okdefer select lemma""".split()
)


class Unknown(Exception):
    """A case the tool refuses to map. `offset` points into the source text."""

    def __init__(self, message: str, offset: int) -> None:
        super().__init__(message)
        self.message = message
        self.offset = offset


@dataclass(frozen=True)
class Edit:
    start: int
    end: int
    text: str


def _skip_string(src: str, i: int) -> int:
    """`i` is on an opening quote; return the index just past the closing one."""
    quote = src[i]
    i += 1
    while i < len(src):
        c = src[i]
        if c == "\\":
            i += 2
            continue
        if c == quote:
            return i + 1
        i += 1
    raise Unknown("unterminated string literal", i)


def _skip_comment(src: str, i: int) -> int:
    if src.startswith("//", i):
        end = src.find("\n", i)
        return len(src) if end < 0 else end
    if src.startswith("/*", i):
        end = src.find("*/", i + 2)
        if end < 0:
            raise Unknown("unterminated block comment", i)
        return end + 2
    raise AssertionError("not a comment")


def _is_ident_char(c: str) -> bool:
    return c.isalnum() or c == "_"


def find_attrs(src: str) -> list[tuple[int, int, int]]:
    """Spans of `#cfg(` attributes: (hash offset, body start, body end).

    Strings and comments are skipped, so the text inside them is never
    taken for an attribute.
    """
    spans: list[tuple[int, int, int]] = []
    i = 0
    n = len(src)
    while i < n:
        c = src[i]
        if c == '"' or c == "'":
            i = _skip_string(src, i)
        elif src.startswith("//", i) or src.startswith("/*", i):
            i = _skip_comment(src, i)
        elif c == "#" and src.startswith("cfg", i + 1) and not _is_ident_char(src[i + 4 : i + 5] or " "):
            if i > 0 and _is_ident_char(src[i - 1]):
                i += 1
                continue
            j = i + 4
            while j < n and src[j] in " \t\r\n":
                j += 1
            if j >= n or src[j] != "(":
                raise Unknown("`#cfg` is not followed by `(`", i)
            depth = 1
            j += 1
            body = j
            while depth > 0:
                if j >= n:
                    raise Unknown("unbalanced parentheses in a #cfg attribute", i)
                d = src[j]
                if d == '"' or d == "'":
                    j = _skip_string(src, j)
                    continue
                if src.startswith("//", j) or src.startswith("/*", j):
                    j = _skip_comment(src, j)
                    continue
                if d == "(":
                    depth += 1
                elif d == ")":
                    depth -= 1
                j += 1
            spans.append((i, body, j - 1))
            i = j
        else:
            i += 1
    return spans


def plan_body(src: str, start: int, end: int) -> list[Edit]:
    """Edits that move one attribute body (src[start:end]) to the dotted notation."""
    edits: list[Edit] = []
    i = start
    last_word = ""
    while i < end:
        c = src[i]
        if c == '"' or c == "'":
            i = _skip_string(src, i)
        elif src.startswith("//", i) or src.startswith("/*", i):
            i = _skip_comment(src, i)
        elif _is_ident_char(c) and not str.isdigit(c):
            j = i
            while j < end and _is_ident_char(src[j]):
                j += 1
            word = src[i:j]
            if word in ("target_os", "feature"):
                i = _plan_atom(src, i, j, end, word, edits)
            else:
                last_word = word
                i = j
        elif c == "=":
            # Nothing valid in a predicate holds `=` any more: a key the tool
            # does not know must not be carried over in silence.
            raise Unknown(f"unknown #cfg key `{last_word}` before `=`", i)
        else:
            i += 1
    return edits


def _plan_atom(src: str, key_at: int, key_end: int, limit: int, key: str, edits: list[Edit]) -> int:
    """Plan one atom starting at `key_at`; return the offset to continue from.

    A bare key (already dotted, `os.linux`-style) is not this tool's business
    and is left alone.
    """
    k = key_end
    while k < limit and src[k] in " \t\r\n":
        k += 1
    if src[k : k + 1] == ".":
        return key_end
    if src[k : k + 1] != "=" or src[k + 1 : k + 2] == "=":
        raise Unknown(f"`{key}` in a #cfg predicate is followed neither by `.` nor by `=`", key_at)
    k += 1
    while k < limit and src[k] in " \t\r\n":
        k += 1
    if k >= limit or src[k] != '"':
        raise Unknown(f"`{key} =` in a #cfg predicate is not followed by a string", key_at)
    lit_end = _skip_string(src, k)
    literal = src[k:lit_end]
    value = literal[1:-1]
    if key == "target_os":
        if value not in OS_NAMES:
            raise Unknown(f"unknown target OS `{value}` in a #cfg predicate", k)
        edits.append(Edit(key_at, lit_end, f"os.{value}"))
    else:
        if not value:
            raise Unknown("empty feature name in a #cfg predicate", k)
        if IDENT.match(value) and value not in KEYWORDS:
            edits.append(Edit(key_at, lit_end, f"feature.{value}"))
        else:
            # The literal is kept byte for byte; escapes and unusual names
            # stay exactly as written.
            edits.append(Edit(key_at, lit_end, f"feature.{literal}"))
    return lit_end


def migrate_text(src: str) -> tuple[str, int]:
    """Return the migrated text and the number of atoms rewritten."""
    edits: list[Edit] = []
    for _, body_start, body_end in find_attrs(src):
        edits.extend(plan_body(src, body_start, body_end))
    if not edits:
        return src, 0
    out: list[str] = []
    pos = 0
    for e in edits:
        out.append(src[pos : e.start])
        out.append(e.text)
        pos = e.end
    out.append(src[pos:])
    return "".join(out), len(edits)


def has_old_notation(src: str) -> bool:
    """True when some attribute still holds an old atom (used by `--check`)."""
    for _, body_start, body_end in find_attrs(src):
        if plan_body(src, body_start, body_end):
            return True
    return False


def location(src: str, offset: int) -> str:
    line = src.count("\n", 0, offset) + 1
    col = offset - (src.rfind("\n", 0, offset) + 1) + 1
    return f"{line}:{col}"


def collect(paths: list[str], recursive: bool) -> list[Path]:
    files: list[Path] = []
    for raw in paths:
        p = Path(raw)
        if p.is_dir():
            if not recursive:
                print(f"migrate-cfg-dotted: `{raw}` is a directory; pass -r to read it recursively", file=sys.stderr)
                raise SystemExit(3)
            files.extend(sorted(q for q in p.rglob("*.nv") if q.is_file()))
        elif p.is_file():
            files.append(p)
        else:
            print(f"migrate-cfg-dotted: no such file: `{raw}`", file=sys.stderr)
            raise SystemExit(3)
    return files


def read(p: Path) -> str:
    # Bytes, decoded as they are: `\r\n` stays `\r\n`, nothing is normalised.
    return p.read_bytes().decode("utf-8")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="migrate-cfg-dotted.py", description=__doc__.split("\n\n")[0])
    parser.add_argument("paths", nargs="+", metavar="PATH", help="a .nv file, or a directory with -r")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="apply the changes (default: preview only)")
    mode.add_argument("--check", action="store_true", help="exit 2 when an old atom remains; print nothing but them")
    parser.add_argument("-r", "--recursive", action="store_true", help="read directories recursively")
    args = parser.parse_args(argv)
    if args.recursive and not any(Path(p).is_dir() for p in args.paths):
        parser.error("-r is only meaningful with a directory")

    files = collect(args.paths, args.recursive)
    if not files:
        print("migrate-cfg-dotted: no .nv files given", file=sys.stderr)
        return 3

    planned: list[tuple[Path, str, str, int]] = []
    unknown: list[str] = []
    for p in files:
        src = read(p)
        try:
            new, count = migrate_text(src)
        except Unknown as u:
            unknown.append(f"{p}:{location(src, u.offset)}: {u.message}")
            continue
        if count:
            planned.append((p, src, new, count))

    if unknown:
        # Everything is read before anything is written: one unmappable atom
        # stops the whole run, so no file is left half-migrated.
        print("migrate-cfg-dotted: unknown case, nothing written:", file=sys.stderr)
        for line in unknown:
            print(f"  {line}", file=sys.stderr)
        return 1

    if args.check:
        for p, _, _, count in planned:
            print(f"{p}: {count} old #cfg atom(s)")
        return 2 if planned else 0

    total = sum(count for _, _, _, count in planned)
    if not planned:
        print(f"migrate-cfg-dotted: nothing to do ({len(files)} file(s))")
        return 0

    for p, old, new, count in planned:
        rel = p.as_posix()
        if args.write:
            p.write_bytes(new.encode("utf-8"))
            print(f"migrate-cfg-dotted: {rel}: {count} atom(s) rewritten")
        else:
            sys.stdout.writelines(
                difflib.unified_diff(
                    old.splitlines(keepends=True), new.splitlines(keepends=True),
                    f"a/{rel}", f"b/{rel}", n=1,
                )
            )
            print(f"migrate-cfg-dotted: {rel}: {count} atom(s) to rewrite (preview)")
    if not args.write:
        print(f"migrate-cfg-dotted: {total} atom(s) in {len(planned)} file(s); rerun with --write to apply")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
