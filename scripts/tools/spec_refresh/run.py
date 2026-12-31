#!/usr/bin/env python3
"""Manual Plan 296 driver. Alula alone selects the next step."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
MACHINE = HERE / "refresh.alula.md"
CHAPTERS = set("syntax types functions ownership protocols contracts modules "
               "conversions effects concurrency runtime".split())
REVIEWS = ("NormReview", "EvidenceReview")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def save(path, data):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    tmp.replace(path)


def git(*args):
    return sp.check_output(["git", *args], cwd=ROOT, text=True).strip()


def step(cli, out, record, signal):
    state = record["snapshot"]
    save(out / "before.json", state)
    event = {"kind": "input", "name": signal}
    save(out / "event.json", event)
    cmd = [cli, "inspect", MACHINE, out / "before.json", out / "event.json", "--json"]
    result = json.loads(sp.check_output(cmd, cwd=ROOT, timeout=30))
    require(result["before"] == state and result["machine"] == "NovaSpecRefresh"
            and (signal == "start" or len([row for row in result["matched_rows"] if not row.startswith("end:")]) == 1),
            "No unique transition")
    record["history"].append(dict(event=event, result=result))
    record["snapshot"] = result["after"]
    save(out / "run.json", record)
    print(state["state"], signal, "->", record["snapshot"]["state"], flush=True)


def check_tree(record):
    require(git("rev-parse", "HEAD") == record["commit"] and not git("status", "--porcelain"),
            "Commit or working tree changed. Start a fresh run on a clean commit.")


def run(out, log, args):
    print("Running", log, flush=True)
    with (out / log).open("w") as stream:
        rc = sp.call(args, cwd=ROOT, stdout=stream, stderr=sp.STDOUT)
    require(rc == 0, f"Exit {rc}, see {out / log}")


def inventory(report, record):
    require(report["commit"] == record["commit"] and not report["dirty"], "Wrong source")
    require(CHAPTERS <= report["chapters"].keys(), "Missing chapter")
    for feature, pair in report["chapters"].items():
        require(pair.get("ru") and pair.get("en"), feature)
    require(report["cases"] and not report["finding_mentions_without_named_case"],
            "Empty suite or unmapped findings")


def checklist(out, report):
    lines = ["# Проверка обеих редакций", "", report["commit"], "",
             "Сверить изменения решений, включая поправки без ссылок из глав.",
             "Проверить смысл условий, исключения, примеры и вывод. Для каждого",
             "ограничения сопоставить исходную пробу и контроль по журналам.",
             "Отдельно проверить обзор, оглавления и внешние ссылки.", ""]
    for name in sorted(report["chapters"]):
        lines.append("## " + name)
        for lang, suffix in (("ru", ".ru.md"), ("en", ".md")):
            path = "spec/" + name + suffix
            lines.append("- [ ] " + path)
            for i, line in enumerate((ROOT / path).read_text().splitlines(), 1):
                if re.search("ограничение Nova Oracle|Nova Oracle limitation|limitation of Nova Oracle",
                             line, re.I):
                    lines.append(f"  - [ ] {path}:{i} {line.strip()}")
            for title in report["headings_without_direct_example"].get(path, []):
                lines.append(f"  - [ ] Проверить пример для раздела «{title}»")
    (out / "review.md").write_text("\n".join(lines) + "\n")


def automate(args, out, record):
    state = record["snapshot"]["state"]
    check_tree(record)
    python = [sys.executable, "-B"]
    audit = python + ["scripts/tools/spec-recheck.py"]
    if args.previous:
        audit += ["--previous", args.previous]
    if state == "Release":
        require(re.fullmatch(r"\d+\.\d+\.\d+", args.version), "Expected X.Y.Z")
        release = git("rev-parse", "oracle-v" + args.version + "^{commit}")
        base = git("rev-parse", "--verify", "--end-of-options", args.base + "^{commit}")
        git("merge-base", "--is-ancestor", release, "HEAD")
        require(base != release, "Use a previous release as the comparison base")
        require(sha(args.nova) == args.sha256, "Oracle SHA-256 mismatch")
        version = sp.check_output([args.nova, "--version"], text=True).strip()
        require(version == "nova " + args.version, version)
        record.update(release=release, base=base, oracle=dict(version=version, sha256=args.sha256))
        run(out, "decisions.diff", ["git", "diff", base, "HEAD", "--", "spec/decisions"])
        run(out, "chapters.diff", ["git", "diff", base, "HEAD", "--", ":(glob)spec/*.md"])
    elif state == "Text":
        run(out, "text.log", audit + ["--out", out / "text"])
        report = read(out / "text/report.json")
        checklist(out, report)
        inventory(report, record)
    elif state == "Examples":
        run(out, "examples.log", ["nova-heavy-slot", "--targeted"] + audit +
            ["--nova", args.nova, "--out", out / "live"])
        report = read(out / "live/report.json")
        inventory(report, record)
        require(report["oracle"] == record["oracle"], "Oracle changed")
        cases = report["cases"]
        expected = read(out / "text/report.json")["cases"]
        require(cases.keys() == expected.keys(), "Inventory changed")
        for path, case in cases.items():
            log = out / "live" / case["log"]
            require(case["sha256"] == expected[path]["sha256"] and case["status"] == "pass"
                    and case["exit"] == 0 and log.stat().st_size > 0, path)
        record["cases"] = len(cases)
    elif state == "Guards":
        for name in ("spec-current.py", "spec-pair-dnums.py", "spec-code-home.py",
                     "spec-retired-names.sh", "doc-language-pairs.sh",
                     "doc-conventions.sh", "no-escaping-links.py"):
            cmd = (python if name.endswith(".py") else ["bash"]) + ["scripts/guards/check-" + name]
            if name == "spec-current.py":
                cmd += ["--base", record["release"]]
            else:
                cmd += ["."]
                if name == "doc-conventions.sh":
                    cmd += [record["release"]]
            run(out, name + ".log", cmd)
        check_tree(record)
        record["proof"] = fingerprints(out)
    else:
        raise ValueError(state)


def fingerprints(out):
    files = [out / n for n in ("decisions.diff", "chapters.diff", "text/report.json",
                               "live/report.json", "text.log", "examples.log")]
    files += sorted(out.glob("*.py.log")) + sorted(out.glob("*.sh.log"))
    files += sorted((out / "live").glob("*.log"))
    return {str(p.relative_to(out)): sha(p) for p in files}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--alula", default="alula")
    sub = parser.add_subparsers(dest="action", required=True)
    start = sub.add_parser("start")
    start.add_argument("--version", required=True)
    start.add_argument("--base", required=True)
    start.add_argument("--nova", type=Path, required=True)
    start.add_argument("--sha256", required=True)
    start.add_argument("--previous", type=Path)
    review = sub.add_parser("review")
    review.add_argument("stage", choices=REVIEWS)
    review.add_argument("decision", choices=["passed", "failed", "stop"])
    review.add_argument("--by", required=True)
    review.add_argument("--notes", required=True, type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    if args.action == "start":
        args.nova = args.nova.resolve(strict=True)
        if args.previous:
            args.previous = args.previous.resolve(strict=True)
        out.mkdir(parents=True, exist_ok=False)
        record = dict(commit=git("rev-parse", "HEAD"), machine=sha(MACHINE), history=[],
                      snapshot=dict(state="Release", started=False, input=None, data=None))
        step(args.alula, out, record, "start")
        while record["snapshot"]["state"] not in REVIEWS:
            try:
                automate(args, out, record)
            except (OSError, ValueError, KeyError, sp.SubprocessError) as error:
                record["error"] = str(error)
                step(args.alula, out, record, "failed")
                raise
            step(args.alula, out, record, "passed")
        print("Manual review pending:", out / "review.md")
    else:
        record = read(out / "run.json")
        require(record["machine"] == sha(MACHINE) and record["snapshot"]["state"] == args.stage,
                "Wrong machine or review stage")
        notes = args.notes.read_text().strip()
        author = args.by.strip()
        require(author and notes and record["commit"] in notes, "Include the commit in review notes")
        if args.decision == "passed":
            check_tree(record)
            require(record["proof"] == fingerprints(out), "Evidence changed")
            if args.stage == "EvidenceReview":
                prior = record["NormReview"]
                require(author.casefold() != prior["by"].casefold() and notes != prior["notes"],
                        "Independent review required")
        record[args.stage] = dict(by=author, notes=notes)
        step(args.alula, out, record, args.decision)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, sp.SubprocessError) as error:
        sys.exit(str(error))
