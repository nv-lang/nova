#!/usr/bin/env python3
"""Check release-note references (release-notes.md sections 7, 9 and 11).

Run on the draft Markdown before publication or on a GitHub release event.
Editorial review still decides which references belong in the notes.

The checker reports line numbers for plain references and a missing
comparison link (tag link for the first release of each compiler). Unreadable input yields no verdict.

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


SECTIONS = ("Upgrading", "Security", "Removed", "Changed", "Deprecated",
            "Fixed", "Added", "Known issues", "Artifacts")


def structure_errors(body, tag):
    """Check the published body or the tracked Markdown used to prepare it."""
    match = re.fullmatch(r"(carina|oracle)-v(\d+)\.(\d+)\.(\d+)", tag)
    if not match:
        return []
    product = match[1]
    first = {"carina": (0, 2, 4), "oracle": (0, 1, 19)}
    if tuple(map(int, match.groups()[1:])) < first[product]:
        return []  # Historical releases predate this check.
    errors = []
    text = re.sub(r"\A\s*<!-- SPDX-License-Identifier: [^>]*-->\s*", "", body).strip()
    title = f"# Nova {product.title()} {tag.split('-v')[1]}"
    if text.startswith("# "):
        heading, _, text = text.partition("\n")
        if not re.fullmatch(re.escape(title) + r"(?: \([^)]+\))?", heading.strip()):
            errors.append("release title does not match tag")
    # Ignore section-like text in fenced examples.
    text = re.sub(r"(?ms)^```[^\n]*\n.*?^```[ \t]*\r?$", "", text)
    parts = re.split(r"(?m)^##[ \t]+(.+?)\s*$", text)
    if not parts[0].strip() or parts[0].lstrip().startswith("#"):
        errors.append("start with a release summary")
    names = parts[1::2]
    if names != [name for name in SECTIONS if name in names]:
        errors.append("unknown, duplicate or out-of-order release section")
    sections = dict(zip(names, parts[2::2]))
    if not set(SECTIONS[1:7]).intersection(names):
        errors.append("missing change category")
    if any(not value.strip() for value in sections.values()):
        errors.append("empty release section")
    if "**Breaking:**" in text and not sections.get("Upgrading", "").strip():
        errors.append("Breaking changes require Upgrading")
    if "sha256sum -c SHA256SUMS" not in sections.get("Artifacts", ""):
        errors.append("Artifacts must include the SHA256SUMS verification command")
    if "Known issues" in sections and "https://" not in sections["Known issues"]:
        errors.append("Known issues must link to public details")
    return errors


def violations(body, repo, tag):
    problems = structure_errors(body, tag)
    comparison = f"https://github.com/{repo}/compare/"
    first_seed = tag == "carina-seed-v0.2.4.1"
    product = re.sub(r"v\d.*$", "", tag)
    previous_tag = re.compile(re.escape(product) + r"v\d+\.\d+\.\d+(?:-[\w.-]+)?")
    initial = tag in {"oracle-v0.1.0", "carina-v0.2.0"}
    has_history = False
    for number, line in enumerate(body.splitlines(), 1):
        for label, url in LINK.findall(line):
            if label.casefold() != "full changelog":
                continue
            if first_seed:
                has_history |= url == f"{comparison}carina-v0.2.4...{tag}"
            elif initial:
                has_history |= url == f"https://github.com/{repo}/tree/{tag}"
            elif url.startswith(comparison):
                previous, separator, current = url[len(comparison):].partition("...")
                has_history |= (
                    bool(separator) and current == tag and previous != tag
                    and bool(previous_tag.fullmatch(previous))
                )
        unlinked = LINK.sub(
            lambda match: "" if match[2].startswith("https://") else match[1], line
        )
        for reference in REFERENCE.finditer(unlinked):
            problems.append(f"line {number}: link {reference[0]} to a public source")
    if first_seed and not has_history:
        problems.append(f"missing Full changelog link comparing carina-v0.2.4 to {tag}")
    elif initial and not has_history:
        problems.append(f"missing Full changelog link to the initial tag {tag}")
    elif not has_history:
        problems.append(f"missing Full changelog link comparing the previous tag to {tag}")
    return problems


def self_test():
    repo = "nv-lang/nova"
    tag = "oracle-v0.1.14"
    compare = "[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.13...oracle-v0.1.14)"
    linked = "[Canopus](https://github.com/nv-lang/canopus) [No.691](https://example.com/bug)"
    for initial, later in (("oracle-v0.1.0", "oracle-v0.1.1"),
                           ("carina-v0.2.0", "carina-v0.2.1")):
        tree = f"[Full changelog](https://github.com/{repo}/tree/{initial})"
        assert not violations(tree, repo, initial)
        assert violations(tree.replace(initial, later), repo, initial)
        assert violations(tree, repo, later)
        wrong = f"[Full changelog](https://github.com/{repo}/compare/{later}...{initial})"
        assert violations(wrong, repo, initial)
    assert not violations(f"{linked}\n{compare}", repo, tag)
    assert len(violations(f"Canopus No.691 D442 plan 279\n{compare}", repo, tag)) == 4
    assert len(violations(f"[D442](spec.md)\n{compare}", repo, tag)) == 1
    assert violations(linked, repo, tag)
    assert violations(compare.replace("0.1.13", "0.1.14"), repo, tag)
    seed = "carina-seed-v0.2.4.1"
    seed_history = f"[Full changelog](https://github.com/{repo}/compare/carina-v0.2.4...{seed})"
    assert not violations(seed_history, repo, seed)
    assert violations(f"D442\n{seed_history}", repo, seed)
    for bad_history in (
        "",
        seed_history.replace("Full changelog", "Build base"),
        seed_history.replace("carina-v0.2.4...", "carina-v0.2.3..."),
        seed_history.replace("carina-v0.2.4...", "carina-seed-v0.2.4..."),
        seed_history.replace(f"carina-v0.2.4...{seed}", f"{seed}...carina-v0.2.4"),
        seed_history.replace("nv-lang/nova", "other/nova"),
        f"[Full changelog](https://github.com/{repo}/tree/{seed})",
    ):
        assert violations(bad_history, repo, seed), bad_history
    assert violations(seed_history.replace(seed, "carina-seed-v0.2.4.2"),
                      repo, "carina-seed-v0.2.4.2")
    sample = ("Alpha.\n## Upgrading\nMigrate.\n## Changed\n- **Breaking:** New rule.\n"
              "## Added\n- Feature.\n## Artifacts\n`sha256sum -c SHA256SUMS`")
    # Pin both sides of the cutoff independently of structure_errors.
    cutoffs = {"carina": (2, 4), "oracle": (1, 19)}
    for product, (minor, patch) in cutoffs.items():
        previous = f"{product}-v0.{minor}.{patch - 1}"
        current = f"{product}-v0.{minor}.{patch}"
        assert not structure_errors("Historical summary.", previous)
        assert structure_errors("Summary only.", current)
        assert not structure_errors(sample, current)
        assert not violations(
            f"{sample}\n[Full changelog](https://github.com/{repo}/compare/{previous}...{current})",
            repo, current,
        )
        other = "oracle" if product == "carina" else "carina"
        other_minor, other_patch = cutoffs[other]
        cross_product = f"{other}-v0.{other_minor}.{other_patch}"
        assert violations(
            f"{sample}\n[Full changelog](https://github.com/{repo}/compare/{cross_product}...{current})",
            repo, current,
        )
        for bad in (sample[6:], sample.replace("## Upgrading", "Migration"),
                    sample.replace("## Changed", "## Added"),
                    sample.replace("## Added", "## Removed"),
                    sample.replace("sha256sum", "checksum"),
                    sample.replace("- Feature.", ""),
                    "# Nova Carina 0.2.3 (alpha)\n" + sample):
            assert structure_errors(bad, current), bad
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
    print("check-release-note-links ok: checked release sections, references and comparison")
    return 0


if __name__ == "__main__":
    sys.exit(main())
