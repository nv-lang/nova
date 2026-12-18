#!/usr/bin/env python3
"""Check the Plan 296 pilot. See docs/dev/spec-maintenance.md for the source format.

WHY: docs/plans/296-spec-consolidation.md (accepted by the owner 2026-11-28).
The specification is two layers in two languages: decision blocks (D-blocks,
normative) and topical pages in English and Russian. Text that is written by
hand in four places drifts apart silently -- a page stops naming the decision
that changed it, one language lags the other, an example stops compiling.
This guard is the "sync guard" that plan asks for: it reads the sources and
refuses the drift instead of trusting that somebody remembered.

WHAT IT CHECKS: the decisions of every block against its topical page; that
each page's source is reviewed not later than MAX_LAG_DAYS after the newest
decision it covers (novac/spec freshness); the English and Russian pairing;
the examples of a page against their executable fixtures under
spec_tests/conformance; and, with --base, that every commit in BASE..HEAD
carries the whole of an atomic specification update together.

HOW TO RUN:
  python3 scripts/guards/check-spec-current.py [--root ROOT] [--base BASE]
  python3 scripts/guards/check-spec-current.py --write-index
  python3 scripts/guards/check-spec-current.py --record-review FEATURE
Exit: 0 -- current; 1 -- drift or a stale review found (each item is named).
The gate calls it with --base. Selftest: scripts/guards/selftest/test-check-spec-current.py.
"""

import argparse
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from graphlib import CycleError, TopologicalSorter
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile

from spec_dblocks import HEAD, SECTION, decision_files, read_lines, scan

DECISIONS = Path("spec/decisions")
SPEC = Path("spec")
INDEX = DECISIONS / "INDEX-by-feature.md"
REVIEWS = SPEC / "nova-spec-reviewed.json"
CONTENTS = {"en": SPEC / "nova-spec.md", "ru": SPEC / "nova-spec.ru.md"}
MAX_LAG_DAYS = 14
METADATA = re.compile(
    r"<!-- feature: ([a-z][a-z0-9-]*); revised-by: (-|D\d+(?: D\d+)*);"
    r" revises: (-|D\d+(?: D\d+)*)(; status: superseded)? -->"
)
CITATION = re.compile(r"\[(D\d+)\]\(([^()\s]+)\)")
EDGE = re.compile(r"\[(D\d+)\]\([^()\s]+\) → (?=\[(D\d+)\]\()")


def chapter_path(feature, language):
    suffix = ".ru.md" if language == "ru" else ".md"
    return SPEC / f"{feature}{suffix}"

EXAMPLE_MARKER = re.compile(r"^<!-- nova-example: ([^\s]+) -->$", re.MULTILINE)
EXAMPLE_OUTPUT = re.compile(r"\n\n(?:[^\n]+\n\n)?```text\n(.*?)^```[ \t]*$", re.MULTILINE | re.DOTALL)
EXAMPLE_CODE = re.compile(r"\n\n```nova\n(.*?)^```[ \t]*$", re.MULTILINE | re.DOTALL)
FIXTURE_ROOT = Path("spec_tests/conformance")


@dataclass(frozen=True)
class Decision:
    feature: str
    path: Path
    successors: frozenset
    predecessors: frozenset
    superseded: bool

    def link(self, number, directory):
        return f"[{number}]({directory}{self.path.name}#current-{number.lower()})"


def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args], stderr=subprocess.PIPE)


def sources(root):
    _, headings, _ = scan(root)
    decisions = {}
    for number, locations in headings.items():
        key = f"D{number}"
        for path, line, lines in locations:
            anchor, metadata = (lines[line:line + 2] + ["", ""])[:2]
            if not any(row.startswith("<!-- feature:") for row in (anchor, metadata)):
                continue
            fields = METADATA.fullmatch(metadata)
            if not fields or anchor != f'<a name="current-d{number}"></a>':
                raise ValueError(f"{path}:{line}: invalid metadata or missing current-d{number} anchor")
            amendment = re.compile(rf"^## {key}(?: V[0-9]+)? amend(?:ment)?\b")
            if any(
                other_path != path
                or (other_lines[other_line - 1].startswith("## ")
                    and not amendment.match(other_lines[other_line - 1]))
                for other_path, other_line, other_lines in locations
                if (other_path, other_line) != (path, line)
            ) or key in decisions:
                raise ValueError(f"{key}: a tagged decision must have a unique heading")
            feature, successors, predecessors, superseded = fields.groups()
            banner = "\n".join(lines[line + 2:line + 10])
            marked = re.search(r"^>[^\w\n]*(?:\*\*)?SUPERSEDED\b", banner, re.M | re.I)
            decisions[key] = Decision(
                feature, Path(path), frozenset(re.findall(r"D\d+", successors)),
                frozenset(re.findall(r"D\d+", predecessors)), bool(superseded or marked)
            )
    if not decisions:
        raise ValueError("no decisions are tagged")
    return decisions


def render_index(decisions):
    for number, entry in decisions.items():
        for links, reciprocal in ((entry.successors, "predecessors"),
                                  (entry.predecessors, "successors")):
            for other in links:
                if (other == number or other not in decisions
                        or number not in getattr(decisions[other], reciprocal)):
                    raise ValueError(f"{number} ↔ {other}: missing reciprocal revision metadata")
        if entry.superseded and not entry.successors:
            raise ValueError(f"{number}: superseded decision needs a successor")
    try:
        TopologicalSorter({key: entry.predecessors for key, entry in decisions.items()}).prepare()
    except CycleError as error:
        raise ValueError(f"cyclic decision revisions: {' → '.join(error.args[1])}") from error
    out = ["# Decisions by feature", "",
           "Generated by `python3 scripts/guards/check-spec-current.py --write-index`.",
           "This index covers decisions tagged for the consolidated specification."]
    for feature in sorted({entry.feature for entry in decisions.values()}):
        out.extend(("", f"## {feature}", "",
                    "| Decision | Revised by | Revises |", "| --- | --- | --- |"))
        for number in sorted(decisions, key=lambda key: int(key[1:])):
            entry = decisions[number]
            if entry.feature != feature:
                continue
            cells = [entry.link(number, "")]
            for group in (entry.successors, entry.predecessors):
                cells.append(", ".join(decisions[key].link(key, "") for key in
                                       sorted(group, key=lambda key: int(key[1:]))) or "—")
            out.append("| " + " | ".join(cells) + " |")
    return "\n".join(out) + "\n"


# The journal keeps a single syntax feature. Its chapters have independent
# citation sets, paired examples and review snapshots.
SYNTAX_PAGES = {"syntax", "types", "functions", "ownership", "protocols", "contracts"}


def feature_pages(feature):
    return SYNTAX_PAGES if feature == "syntax" else {feature}


def tracked_features(decisions):
    return {page for entry in decisions.values() for page in feature_pages(entry.feature)}


def without_code_fences(body):
    return re.sub(r"^ {0,3}(`{3,}|~{3,})[^\n]*\n.*?(^ {0,3}\1[ \t]*$|\Z)",
                  "", body, flags=re.MULTILINE | re.DOTALL)


def check_provenance(root, decisions):
    features = tracked_features(decisions)
    expected = {chapter_path(feature, language): feature
                for feature in features for language in CONTENTS}
    chapter_sources = {}
    for filename, feature in sorted(expected.items()):
        body = (root / filename).read_text(encoding="utf-8")
        body = without_code_fences(body)
        citations = set()
        for match in CITATION.finditer(body):
            key = match[1]
            if key not in decisions or match[0] != decisions[key].link(key, "decisions/"):
                raise ValueError(f"{filename}: invalid decision link {match[0]}")
            citations.add(key)
        required = {key for key, entry in decisions.items()
                    if entry.feature == feature and feature != "syntax"}
        if required - citations:
            raise ValueError(f"{filename}: missing sources {sorted(required - citations)}")
        if feature in chapter_sources and chapter_sources[feature] != citations:
            raise ValueError(f"{filename}: source citations differ between languages")
        chapter_sources[feature] = citations
        edges = set(EDGE.findall(body))
        for key in citations:
            entry = decisions[key]
            if entry.superseded and not any((key, successor) in edges for successor in entry.successors):
                raise ValueError(f"{filename}: record the successor of superseded {key} with →")
        for old, new in edges:
            if new not in decisions[old].successors:
                raise ValueError(f"{filename}: revision {old} → {new} is absent from the index")
    if "syntax" in chapter_sources:
        required = {key for key, entry in decisions.items() if entry.feature == "syntax"}
        cited = set().union(*(chapter_sources[page] for page in SYNTAX_PAGES))
        if required - cited:
            raise ValueError(f"syntax: missing sources {sorted(required - cited)}")
    return chapter_sources


def check_contents(root, features):
    for language, index in CONTENTS.items():
        text = without_code_fences((root / index).read_text(encoding="utf-8"))
        text = re.sub(r"<!--.*?(?:-->|\Z)", "", text, flags=re.DOTALL)
        for feature in sorted(features):
            page = chapter_path(feature, language)
            if not re.search(r"\[[^\]\n]+\]\(" + re.escape(page.name) + r"\)", text):
                raise ValueError(f"{index}: missing link to {page.name}")


def example_sections(body):
    """Match fixtures to the nearest heading, without counting examples in a sibling."""
    parts = re.split(r"^#{2,6} (.+)$", without_code_fences(body), flags=re.MULTILINE)
    for title, text in zip(parts[1::2], parts[2::2]):
        yield title, EXAMPLE_MARKER.findall(text)


def syntax_example_groups(body):
    groups = []
    for title, examples in example_sections(body):
        if title in {"Topics moved to other chapters", "Разделы в других главах"}:
            continue
        if not examples:
            raise ValueError(f"syntax: missing example under {title}")
        groups.append(examples)
    return groups


def check_examples(root, features):
    tracked = {chapter_path(feature, language): feature
               for feature in features for language in CONTENTS}
    reviewed_fixtures = {}
    fixture_root = (root / FIXTURE_ROOT).resolve()
    for path in sorted((root / SPEC).glob("*.md")):
        body = path.read_text(encoding="utf-8")
        markers = list(EXAMPLE_MARKER.finditer(body))
        if body.count("<!-- nova-example:") != len(markers):
            raise ValueError(f"{path.name}: malformed nova-example marker")
        feature = tracked.get(path.relative_to(root))
        if feature:
            nova_blocks = re.findall(r"^ {0,3}(?:`{3,}|~{3,})[ \t]*nova(?:[ \t].*)?$",
                                    body, re.MULTILINE)
            if len(nova_blocks) != len(markers):
                raise ValueError(f"{path.name}: every Nova code block must reference a fixture")
            referenced = (syntax_example_groups(body) if feature == "syntax"
                          else sorted(marker[1] for marker in markers))
            if feature in reviewed_fixtures and reviewed_fixtures[feature] != referenced:
                raise ValueError(f"{path.name}: example fixtures differ between languages")
            reviewed_fixtures[feature] = referenced
        for marker in markers:
            fixture = (path.parent / marker[1]).resolve()
            block = EXAMPLE_CODE.match(body, marker.end())
            if not block:
                raise ValueError(f"{path.name}: nova-example must precede a Nova code block")
            if not fixture.is_relative_to(fixture_root) or fixture.suffix != ".nv":
                raise ValueError(f"{path.name}: nova-example must reference a conformance fixture")
            source = fixture.read_text(encoding="utf-8")
            code = re.sub(r"\A(?:[ \t]*(?://[^\n]*)?\n)*", "", source)
            if code.rstrip("\n") != block[1].rstrip("\n"):
                raise ValueError(f"{path.name}: example differs from {marker[1]}")
            expected = re.findall(r"^// EXPECT_STDOUT(?: (.*))?$", source, re.MULTILINE)
            if not expected and re.search(r"(?m)^[ \t]*(?:[^/\n]*=>[ \t]*)?print(?:ln)?\s*\(", code):
                raise ValueError(f"{path.name}: declare EXPECT_STDOUT in {marker[1]}")
            if expected:
                output = EXAMPLE_OUTPUT.match(body, block.end())
                if not output or output[1] != "\n".join(expected) + "\n":
                    raise ValueError(f"{path.name}: show exact output immediately after {marker[1]}")


def assert_pair(paths, label, pairs):
    changed = set(paths)
    for name, pair in pairs.items():
        count = len(pair & changed)
        if count == 1:
            raise ValueError(f"{label}: change both languages for {name}")


def check_sync(root, base, features):
    pairs = {feature: {chapter_path(feature, language).as_posix() for language in CONTENTS}
             for feature in features}
    pairs["nova-spec"] = {path.as_posix() for path in CONTENTS.values()}
    pathspec = sorted(set().union(*pairs.values()))
    if base:
        # Keep commit boundaries: two separate one-language commits cannot cancel out.
        log = git(root, "log", "--format=%x1e%h", "--name-only", "-z", "--no-renames",
                  "--diff-merges=first-parent", f"{base}..HEAD", "--", *pathspec).decode()
        for record in log.split("\x1e")[1:]:
            label, _, paths = record.partition("\n")
            assert_pair([path.strip("\n") for path in paths.split("\0")], label.strip("\0"), pairs)
    changed = git(root, "diff", "--name-only", "--no-renames", "-z", "HEAD", "--", *pathspec)
    untracked = git(root, "ls-files", "--others", "--exclude-standard", "-z", "--", *pathspec)
    assert_pair((changed + untracked).decode().split("\0"), "working tree", pairs)


def decision_blocks(lines):
    blocks = {}
    number = None
    fence = False
    for line in lines:
        if line.lstrip().startswith("```"):
            fence = not fence
        heading = HEAD.match(line) if not fence else None
        if heading:
            number = f"D{heading[2]}"
            blocks.setdefault(number, [])
        elif not fence and line.startswith("## "):
            number = None
        if number:
            blocks[number].append(line)
    return blocks


def block_digest(number, lines):
    norm = "\n".join(line for line in lines if not METADATA.fullmatch(line)
                     and line != f'<a name="current-{number.lower()}"></a>')
    return sha256(norm.strip().encode()).hexdigest()


def digests(files):
    return {(path, number): block_digest(number, block) for path, lines in files
            for number, block in decision_blocks(lines).items()}


def commit_diffs(root, base):
    raw = git(root, "log", "--reverse", "--topo-order", "--full-history", "--raw",
              "--no-abbrev", "--no-renames", "--diff-merges=first-parent",
              "--format=%x1e%h", "-z", f"{base}..HEAD", "--", str(SPEC)).decode()
    for record in raw.split("\x1e")[1:]:
        commit, *fields = record.strip("\0").split("\0")
        changes = {}
        for header, path in zip(fields[::2], fields[1::2]):
            _, _, before, after, _ = header.split()
            changes[Path(path)] = (before, after)
        yield commit, changes


def read_blobs(root, object_ids):
    requested = sorted({oid for oid in object_ids if oid.strip("0")})
    if not requested:
        return {}
    raw = subprocess.check_output(
        ["git", "-C", str(root), "cat-file", "--batch"],
        input=("\n".join(requested) + "\n").encode(), stderr=subprocess.PIPE,
    )
    blobs = {}
    with BytesIO(raw) as stream:
        for reference in requested:
            header = stream.readline().decode().split()
            if header[-1:] == ["missing"] and ":" in reference:
                continue
            if len(header) != 3 or header[1] != "blob":
                raise ValueError(f"cannot read Git blob {reference}")
            blobs[reference] = stream.read(int(header[2])).decode()
            stream.read(1)
    return blobs


def metadata(block):
    if len(block) > 2:
        return METADATA.fullmatch(block[2])
    return None


def replacement_refs(block):
    refs = set()
    in_section = False
    fence = False
    for line in block:
        if line.lstrip().startswith("```"):
            fence = not fence
            continue
        if fence:
            continue
        if line.startswith("### "):
            in_section = bool(SECTION.match(line))
        change = re.match(r"^>[\s*]*(?:Амендирует|Расширяет|Уточняет|Заменяет|Amends|Supersedes)\b", line, re.I)
        replaced = re.match(r"^(?:>\s*)?\*{0,2}(D\d+)\s+(?:is superseded|заменён)\b", line, re.I)
        if in_section or change:
            refs.update(re.findall(r"\bD\d+\b", line))
        if replaced:
            refs.add(replaced[1].upper())
    return refs


def check_commit_discipline(root, base):
    if not base:
        return
    relevant = []
    objects = set()
    for commit, changes in commit_diffs(root, base):
        decisions = {path for path in changes if path.parent == DECISIONS
                     and path.suffix == ".md" and path != INDEX}
        if not decisions and REVIEWS not in changes:
            continue
        review_refs = (f"{commit}^:{REVIEWS.as_posix()}", f"{commit}:{REVIEWS.as_posix()}")
        objects.update(review_refs)
        objects.update(oid for path in decisions for oid in changes[path])
        relevant.append((commit, changes, decisions, review_refs))
    blobs = read_blobs(root, objects)
    for commit, changes, paths, review_refs in relevant:
        if not any(reference in blobs for reference in review_refs):
            continue  # Commit predates the topical-page review ledger.
        reviews = [json.loads(blobs.get(reference, "{}")) for reference in review_refs]
        by_source = {}
        for review in reviews:
            for feature, ids in review.items():
                for number in ids:
                    by_source.setdefault(number, set()).add(feature)
        required = {}
        index_changed = False
        for path in sorted(paths):
            old, new = (decision_blocks(blobs.get(oid, "").splitlines()) for oid in changes[path])
            for number in sorted(old.keys() | new.keys()):
                before = old.get(number, [])
                after = new.get(number, [])
                if before == after:
                    continue
                prev_tag, next_tag = metadata(before), metadata(after)
                prior_fields = prev_tag.groups() if prev_tag else None
                next_fields = next_tag.groups() if next_tag else None
                if not next_tag and not prev_tag and not before:
                    covers = replacement_refs(after) & by_source.keys()
                    if covers:
                        raise ValueError(f"{commit}: tag {number}; it revises {', '.join(sorted(covers))}")
                features = set(by_source.get(number, ()))
                # Every citing page is already in by_source. Fall back to the
                # tagged page only when the corresponding snapshot has no owner.
                for tag, snapshot in zip((prev_tag, next_tag), reviews):
                    if tag and not any(number in snapshot.get(page, {})
                                       for page in feature_pages(tag[1])):
                        features.add(tag[1])
                if not features:
                    continue
                prior_index = prior_fields[:3] if prior_fields else None
                next_index = next_fields[:3] if next_fields else None
                if prior_index != next_index:
                    index_changed = True
                before_hash = block_digest(number, before) if before else None
                after_hash = block_digest(number, after) if after else None
                if prior_fields != next_fields or before_hash != after_hash:
                    for feature in features:
                        still_cited = number in reviews[1].get(feature, {})
                        primary = (next_tag and next_tag[1] == feature and not any(
                            number in reviews[1].get(page, {}) for page in feature_pages(feature)))
                        required[feature, number] = after_hash if still_cited or primary else None
        for feature in reviews[0].keys() | reviews[1].keys():
            old = reviews[0].get(feature, {})
            new = reviews[1].get(feature, {})
            for number in old.keys() | new.keys():
                if old.get(number) != new.get(number):
                    required.setdefault((feature, number), new.get(number))
        for (feature, number), digest in sorted(required.items()):
            if any(chapter_path(feature, language) not in changes for language in CONTENTS):
                raise ValueError(f"{commit}: {number}: update both {feature} pages in the same commit")
            if reviews[1].get(feature, {}).get(number) != digest:
                raise ValueError(f"{commit}: {number}: update the {feature} review snapshot in the same commit")
        if index_changed and INDEX not in changes:
            raise ValueError(f"{commit}: update the feature index with the revision metadata")


def read_reviews(root):
    file = root / REVIEWS
    return json.loads(file.read_text(encoding="utf-8")) if file.exists() else {}


def decision_hashes(root, decisions):
    files = [(Path(path).relative_to(root), read_lines(path)) for path in decision_files(root)]
    hashes = digests(files)
    return {key: hashes[entry.path, key] for key, entry in decisions.items()}


def check_freshness(root, decisions, chapter_sources, today):
    reviews = read_reviews(root)
    if set(reviews) != set(chapter_sources):
        raise ValueError("review snapshots must cover all chapter pairs")
    current = decision_hashes(root, decisions)
    drift = {}
    for feature, reviewed in reviews.items():
        expected = chapter_sources[feature]
        if set(reviewed) - expected:
            raise ValueError(f"{feature}: remove obsolete sources from the review snapshot")
        for key in expected:
            if current[key] != reviewed.get(key):
                drift[feature, key] = reviewed.get(key)
    if not drift:
        return
    if git(root, "rev-parse", "--is-shallow-repository").strip() == b"true":
        raise ValueError("freshness with changed sources requires full Git history")
    cutoff = today - timedelta(days=MAX_LAG_DAYS)
    revision = git(root, "rev-list", "--first-parent", "-1", f"--before={cutoff.isoformat()}", "HEAD").strip()
    if not revision:
        print("check-spec-current freshness: changed sources are within the grace period")
        return
    archive = git(root, "archive", revision.decode(), "spec")
    with tarfile.open(fileobj=BytesIO(archive)) as tree:
        files = {Path(member.name): tree.extractfile(member).read().decode()
                 for member in tree if member.isfile()}
    previous = digests((path, body.splitlines()) for path, body in files.items()
                       if path.parent == DECISIONS and path.suffix == ".md")
    prior_reviews = json.loads(files.get(REVIEWS, "{}"))
    stale = []
    for (feature, key), reviewed in drift.items():
        old_source = previous.get((decisions[key].path, key))
        old_review = prior_reviews.get(feature, {}).get(key)
        if feature in prior_reviews and old_review == reviewed and old_source != reviewed:
            stale.append(f"{key} ({feature})")
    if stale:
        raise ValueError(f"unreviewed decisions exceed {MAX_LAG_DAYS} days: {', '.join(sorted(stale))}")
    pending = ", ".join(f"{key} ({feature})" for feature, key in sorted(drift))
    print(f"check-spec-current freshness: review pending for {pending}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path("."))
    parser.add_argument("--base", help="check language pairing and decision updates in each commit in BASE..HEAD")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write-index", action="store_true")
    mode.add_argument("--record-review", metavar="FEATURE", help="record reviewed source hashes for both languages")
    args = parser.parse_args()
    root = args.root.resolve()
    try:
        decisions = sources(root)
        index = render_index(decisions)
        if args.write_index:
            (root / INDEX).write_text(index, encoding="utf-8", newline="\n")
            return 0
        chapter_sources = check_provenance(root, decisions)
        if args.record_review:
            if args.record_review not in chapter_sources:
                raise ValueError(f"unknown feature {args.record_review}")
            hashes = decision_hashes(root, decisions)
            reviews = read_reviews(root)
            reviews[args.record_review] = {key: hashes[key] for key in chapter_sources[args.record_review]}
            (root / REVIEWS).write_text(json.dumps(reviews, indent=2, sort_keys=True) + "\n",
                                        encoding="utf-8", newline="\n")
            return 0
        if (root / INDEX).read_text(encoding="utf-8") != index:
            raise ValueError("feature index is stale; run with --write-index")
        check_contents(root, chapter_sources)
        check_examples(root, chapter_sources)
        check_sync(root, args.base, chapter_sources)
        check_commit_discipline(root, args.base)
        check_freshness(root, decisions, chapter_sources, datetime.now(timezone.utc))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"check-spec-current: FAIL: {error}", file=sys.stderr)
        return 1
    print("check-spec-current ok: sync, provenance, freshness, feature index, examples and commit discipline")
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    sys.stderr.reconfigure(encoding="utf-8", newline="\n")
    sys.exit(main())
