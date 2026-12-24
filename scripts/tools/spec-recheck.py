#!/usr/bin/env python3
"""Repeat the bilingual specification audit. See docs/dev/spec-maintenance.md."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
GUARDS = ROOT / "scripts/guards"
sys.path.insert(0, str(GUARDS))
guard = runpy.run_path(str(GUARDS / "check-spec-current.py"))


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def inventory():
    features = guard["tracked_features"](guard["sources"](ROOT))
    guard["check_examples"](ROOT, features)
    cases = {}
    for feature in sorted(features):
        page = ROOT / guard["chapter_path"](feature, "en")
        for marker in guard["EXAMPLE_MARKER"].findall(page.read_text(encoding="utf-8")):
            path = (page.parent / marker).resolve().relative_to(ROOT)
            cases[str(path)] = {"example": feature}
    for folder in ("neg", "standalone"):
        for path in sorted((ROOT / "spec_tests/conformance" / folder).glob("*.nv")):
            match = re.match(r"p296_?(\d+)", path.stem)
            if match:
                cases.setdefault(str(path.relative_to(ROOT)), {})["finding"] = int(match[1])
            elif folder == "neg" and path.stem.startswith("spec_"):
                cases.setdefault(str(path.relative_to(ROOT)), {})["negative_example"] = True
            elif path.stem.startswith("cfg4218_"):
                cases.setdefault(str(path.relative_to(ROOT)), {})["decision"] = "D99"
    for path, case in cases.items():
        case["sha256"] = digest(ROOT / path)
    return cases


def run_cases(binary, cases, output):
    env = dict(os.environ, NOVA_JOBS="2", NOVA_MULTI_TU_JOBS="2", RAYON_NUM_THREADS="2",
               NOVA_MAXPROCS="2", NOVA_MULTI_TU="1")
    for path, case in cases.items():
        log = output / (path.replace("/", "_") + ".log")
        args = [str(binary), "test", path, "--jobs", "2", "--full", "--toolchain", "clang"]
        with log.open("wb") as stream:
            try:
                code = subprocess.run(args, cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                                      stdout=stream, stderr=subprocess.STDOUT, timeout=180).returncode
            except subprocess.TimeoutExpired:
                code = 124
        text = log.read_text(encoding="utf-8", errors="replace")
        passed = code == 0 and bool(re.search(r"^PASS: 1 +FAIL: 0\b", text, re.M))
        case.update(status="pass" if passed else "fail", exit=code, log=log.name)
        print(case["status"], path, flush=True)


def findings(text):
    numbers = set()
    for group in re.findall(r"(?:findings?|находк[аиуе])\s+(\d+(?:(?:\s*[,–-]\s*|\s+(?:and|и)\s+)\d+)*)", text, re.I):
        for start, stop in re.findall(r"(\d+)(?:\s*[–-]\s*(\d+))?", group):
            numbers.update(range(int(start), int(stop or start) + 1))
    return sorted(numbers)


def sections(page):
    body = page.read_text(encoding="utf-8")
    headings = list(re.finditer(r"^## (.+)$", body, re.M))
    rows = []
    for i, heading in enumerate(headings):
        part = body[heading.start():headings[i+1].start() if i+1 < len(headings) else None]
        text = guard["without_code_fences"](part)
        rows.append({
            "line": body.count("\n", 0, heading.start()) + 1,
            "title": heading[1],
            "decisions": sorted(set(re.findall(r"\bD\d+\b", text))),
            "diagnostics": dict(Counter(re.findall(r"\b[EW]_[A-Z0-9_]+\b", text))),
            "findings": findings(text),
            "examples": guard["EXAMPLE_MARKER"].findall(part),
            "sha256": hashlib.sha256(part.encode()).hexdigest(),
        })
    return rows


def compare_pair(feature, en, ru):
    if not en or len(en) != len(ru):
        raise ValueError(f"{feature}: section counts {len(en)} / {len(ru)}")
    for i, (left, right) in enumerate(zip(en, ru), 1):
        for key in ("decisions", "diagnostics", "examples", "findings"):
            if left[key] != right[key]:
                raise ValueError(f"{feature} §{i}: {key} differ at EN:{left['line']} RU:{right['line']}")


def check_links(pages):
    from urllib.parse import unquote, urlsplit
    from markdown_it import MarkdownIt
    md = MarkdownIt("commonmark").enable("table")
    counts = Counter()
    targets = {}
    for page in pages:
        for block in md.parse(page.read_text(encoding="utf-8")):
            for token in block.children or []:
                if token.type != "link_open":
                    continue
                href = token.attrGet("href")
                url = urlsplit(href)
                fragment = unquote(url.fragment)
                if url.scheme or url.netloc:
                    blob = re.fullmatch(r"https://github.com/nv-lang/nova/blob/([a-f0-9]+)/([^#]+)(?:#L\d+)?", href)
                    if not blob:
                        counts["external_skipped"] += 1
                        continue
                    data = git("show", blob[1] + ":" + unquote(blob[2]))
                    counts["git_blob"] += 1
                else:
                    path = (page.parent / unquote(url.path)).resolve() if url.path else page
                    if not path.is_relative_to(ROOT) or not path.exists():
                        raise ValueError(f"{page.name}: missing or unsafe target {href}")
                    counts["local"] += 1
                    if not fragment:
                        continue
                    if path not in targets:
                        targets[path] = path.read_text(encoding="utf-8")
                    data = targets[path]
                if not fragment:
                    continue
                if re.fullmatch(r"L\d+", fragment):
                    valid = 1 <= int(fragment[1:]) <= len(data.splitlines())
                elif fragment.startswith("current-d"):
                    valid = data.count(f'name="{fragment}"') == 1
                else:
                    anchors = {re.sub(r"[^\w -]", "", h.lower()).replace(" ", "-")
                               for h in re.findall(r"^#+ (.*)", data, re.M)}
                    valid = fragment in anchors or f'id="{fragment}"' in data or f'name="{fragment}"' in data
                if not valid:
                    raise ValueError(f"{page.name}: unresolved {href}")
    return dict(counts)


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, encoding="utf-8")


def audit():
    cases = inventory()
    chapters = {}
    pages = [ROOT / path for path in guard["CONTENTS"].values()]
    pages.extend((ROOT / "spec/overview.md", ROOT / "spec/overview.ru.md"))
    decisions = guard["sources"](ROOT)
    for feature in sorted(guard["tracked_features"](decisions)):
        pair = {}
        for lang in ("en", "ru"):
            page = ROOT / guard["chapter_path"](feature, lang)
            pages.append(page)
            pair[lang] = sections(page)
        compare_pair(feature, pair["en"], pair["ru"])
        chapters[feature] = pair
    hashes = {}
    for path in guard["decision_files"](ROOT):
        for number, lines in guard["decision_blocks"](guard["read_lines"](path)).items():
            hashes[f"{Path(path).relative_to(ROOT)}#{number}"] = hashlib.sha256("\n".join(lines).encode()).hexdigest()
    return {"schema": 1, "commit": git("rev-parse", "HEAD").strip(),
            "dirty": bool(git("status", "--porcelain")), "links": check_links(pages),
            "chapters": chapters, "decisions": hashes, "cases": cases}


def changes(old, new):
    def entries(report):
        values = dict(report["decisions"])
        for feature, pair in report["chapters"].items():
            for lang, rows in pair.items():
                for index, row in enumerate(rows, 1):
                    values[f"{feature}.{lang}#{index}"] = row["sha256"]
        for path, case in report["cases"].items():
            values[path] = (case["sha256"], case.get("status", "not_run"))
        return values
    before, after = entries(old), entries(new)
    return {"added": sorted(after.keys() - before.keys()),
            "removed": sorted(before.keys() - after.keys()),
            "changed": sorted(k for k in before.keys() & after.keys() if before[k] != after[k])}


def write_report(output, report):
    cases = report["cases"]
    coverage = {}
    for feature, pair in report["chapters"].items():
        for lang, rows in pair.items():
            for row in rows:
                for number in row["findings"]:
                    coverage.setdefault(number, []).append(
                        f"{guard['chapter_path'](feature, lang)}:{row['line']}")
    report["finding_mentions_without_named_case"] = {
        str(n): refs for n, refs in sorted(coverage.items())
        if not any(case.get("finding") == n for case in cases.values())}
    counts = Counter(case.get("status", "not_run") for case in cases.values())
    report["counts"] = dict(counts)
    gaps = {}
    for feature in report["chapters"]:
        for lang in ("en", "ru"):
            page = guard["chapter_path"](feature, lang)
            body = (ROOT / page).read_text(encoding="utf-8")
            missing = [title for title, examples in guard["example_sections"](body)
                       if not examples and title not in
                       {"Topics moved to other chapters", "Разделы в других главах"}]
            if missing:
                gaps[str(page)] = missing
    report["headings_without_direct_example"] = gaps
    (output / "report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n",
                                        encoding="utf-8")
    print(report["commit"], report["links"], dict(counts))
    print("Finding numbers without a named case:", len(report["finding_mentions_without_named_case"]))
    return int(bool(counts["fail"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path, help="new report directory")
    parser.add_argument("--previous", type=Path, help="earlier report.json")
    parser.add_argument("--nova", type=Path, help="run each fixture with this Oracle binary")
    args = parser.parse_args()
    previous = None
    if args.previous:
        previous = json.loads(args.previous.read_text(encoding="utf-8"))
        if previous.get("schema") != 1:
            parser.error("unsupported report schema")
    report = audit()
    args.out.mkdir(parents=True, exist_ok=False)
    if args.nova:
        binary = args.nova.resolve(strict=True)
        version = subprocess.check_output([str(binary), "--version"], text=True).strip()
        report["oracle"] = {"version": version, "sha256": digest(binary)}
        print(report["oracle"], flush=True)
        run_cases(binary, report["cases"], args.out)
    if previous:
        report["previous"] = {"commit": previous["commit"], "oracle": previous.get("oracle")}
        report["changes"] = changes(previous, report)
        print({key: len(items) for key, items in report["changes"].items()})
    return write_report(args.out, report)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, ImportError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
