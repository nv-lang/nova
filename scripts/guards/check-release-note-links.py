#!/usr/bin/env python3
"""Check release-note references (release-notes.md sections 7, 9 and 11).

Run on the draft Markdown before publication or on a GitHub release event.
Editorial review still decides which references belong in the notes.

The checker reports line numbers for plain references and a missing
comparison link. Unreadable input yields no verdict.

Guard self-test integration: docs/plans/231-bug-cycle-exit.md.
"""

import argparse
import json
import re
import sys
from pathlib import Path


if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")


REFERENCE = re.compile(
    r"(?<![\w/])(?:(?:№|No\.)\s*\d+|D\d{2,4}|plan\s+\d+(?:\.\d+)*"
    r"|Canopus|Polaris|Alula|nova-compress)(?![\w-])",
    re.IGNORECASE,
)
LINK = re.compile(r"(?<!!)\[([^\[\]\n]+)\]\(([^\s)]+)\)")


def violations(body, repo, tag):
    problems = []
    comparison = f"https://github.com/{repo}/compare/"
    product = re.sub(r"v\d.*$", "", tag)
    previous_tag = re.compile(re.escape(product) + r"v\d+\.\d+\.\d+(?:-[\w.-]+)?")
    has_comparison = False
    for number, line in enumerate(body.splitlines(), 1):
        for label, url in LINK.findall(line):
            if label.casefold() == "full changelog" and url.startswith(comparison):
                previous, separator, current = url[len(comparison):].partition("...")
                has_comparison |= (
                    bool(separator) and current == tag and previous != tag
                    and bool(previous_tag.fullmatch(previous))
                )
        unlinked = LINK.sub(
            lambda match: "" if match[2].startswith("https://") else match[1], line
        )
        for reference in REFERENCE.finditer(unlinked):
            problems.append(f"line {number}: link {reference[0]} to a public source")
    if not has_comparison:
        problems.append(f"missing Full changelog link comparing the previous tag to {tag}")
    return problems


def self_test():
    repo = "nv-lang/nova"
    tag = "oracle-v0.1.14"
    compare = "[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.13...oracle-v0.1.14)"
    linked = "[Canopus](https://github.com/nv-lang/canopus) [No.691](https://example.com/bug)"
    assert not violations(f"{linked}\n{compare}", repo, tag)
    assert len(violations(f"Canopus No.691 D442 plan 279\n{compare}", repo, tag)) == 4
    assert len(violations(f"[D442](spec.md)\n{compare}", repo, tag)) == 1
    assert violations(linked, repo, tag)
    assert violations(compare.replace("0.1.13", "0.1.14"), repo, tag)
    print("check-release-note-links ok: reference and comparison self-tests passed")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--file", type=Path)
    source.add_argument("--event", type=Path)
    source.add_argument("--self-test", action="store_true")
    parser.add_argument("--repo", default="nv-lang/nova")
    parser.add_argument("--tag")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    try:
        if args.event:
            event = json.loads(args.event.read_text(encoding="utf-8"))
            repo = event["repository"]["full_name"]
            tag = event["release"]["tag_name"]
            body = event["release"]["body"] or ""
        else:
            if not args.tag:
                parser.error("--tag is required with --file")
            repo, tag = args.repo, args.tag
            body = args.file.read_text(encoding="utf-8-sig")
    except (OSError, ValueError, KeyError) as error:
        print(f"check-release-note-links: NO VERDICT: {error}", file=sys.stderr)
        return 2
    problems = violations(body, repo, tag)
    if problems:
        print("check-release-note-links: FAIL\n" + "\n".join(problems), file=sys.stderr)
        return 1
    print("check-release-note-links ok: reference formatting and comparison link checked")
    return 0


if __name__ == "__main__":
    sys.exit(main())
