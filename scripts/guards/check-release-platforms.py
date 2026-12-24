#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# check-release-platforms.py -- a release is released only with ALL THREE platforms.
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# WHY. Owner's word, 2026-12-12: "в релиз всегда включать виндовс + линукс
# сборки -- страж". The release oracle-v0.1.14 (265cb7f0a) was published
# with a Linux package, sources and SHA256SUMS and NO Windows package. The
# direct cause was form, not a broken build: .github/workflows/
# oracle-release-linux.yml runs on a push of an oracle-v* tag, while
# windows-oracle-package.yml ran only by hand (workflow_dispatch) and
# uploaded an Actions artifact, so the Windows package never appeared
# unless somebody remembered. For 0.1.14 the owner decided to skip; this
# guard does not judge that release retroactively -- it judges the CLASS:
# a release without one of the platforms is not a released release.
#
# WHAT IT JUDGES, two modes.
#
# Static (no arguments, no network; tier `loop`):
#   * all packaging workflows, oracle-release-linux.yml, oracle-release-macos.yml and
#     windows-oracle-package.yml, start on a push of the SAME tag patterns
#     and those patterns cover oracle-vX.Y.Z -- otherwise one platform's
#     package appears only by hand;
#   * every `actions/upload-artifact` step in each carries
#     `if-no-files-found: error` -- otherwise a build that produced nothing
#     uploads nothing and stays green;
#   * the release chain workflow (oracle-release.yml) exists, starts on the
#     completion of all three packaging workflows, carries `contents: write` (the
#     right to build the draft) and invokes scripts/release/oracle_release.py
#     attach WITHOUT --publish -- otherwise assets are attached by hand or
#     the release is published before editorial review.
# The triggers are read by indentation, not by a YAML library: the gate's
# python has no PyYAML guaranteed, and two parsers would be two truths.
#
# Live (`--tag oracle-vX.Y.Z`): asks GitHub for the release of that tag and
# judges its assets:
#   * nova-oracle-<ver>-linux-x86_64.tar.gz, nova-oracle-<ver>-windows-x86_64.zip
#     plus both macOS archives and SHA256SUMS are present;
#   * every line of SHA256SUMS names an asset that exists;
#   * every asset except SHA256SUMS is named in SHA256SUMS;
#   * where GitHub reports an asset digest, it equals the line's hash.
# With `--draft` the same judgement is made on the DRAFT release of the tag,
# before publication: build the draft -> run the guard with --draft ->
# publish -> run it again without the flag. A draft is visible only with a
# token (GH_TOKEN or GITHUB_TOKEN).
#
# Exit codes -- three different words (docs/dev/gate-guard-conventions.md,
# G9 and G16):
#   0 -- judged, and everything it asks for is there;
#   1 -- judged, and something is MISSING: a release without a platform is
#        this, never an exception to keep in a baseline;
#   2 -- NO VERDICT: no network, no token for a draft, rate limit, the API
#        answered with an error, or there is no release for that tag. Nothing
#        was established; 2 is neither a pass nor a FAIL.
#
# HOW TO RUN:
#   python3 scripts/guards/check-release-platforms.py [ROOT]        static
#   python3 scripts/guards/check-release-platforms.py ROOT --tag oracle-v0.1.15
#   python3 scripts/guards/check-release-platforms.py ROOT --tag oracle-v0.1.15 --draft
# The static mode is called from scripts/gate.sh (step "release platforms").
# The live mode is run by hand along the release chain; it is not in the gate.
# Since Oracle 0.1.19 (owner's word, 2026-12-17: the macOS build is a
# release artifact) the third platform is judged the same way:
# oracle-release-macos.yml fires on the same tag push, uploads strictly, and
# nova-oracle-<ver>-macos-<arch>.tar.gz is required for arm64 and x86_64. A release of a tag
# that predates the third platform is not judged retroactively.
# Registry: docs/plans/221.1-bug-sweep.md, entry "check-release-platforms".
# Selftest: scripts/guards/selftest/test-check-release-platforms.py.
"""check-release-platforms: a release without one of the platforms is not released.

Owner's word 2026-12-12: Windows and Linux packages are always both in a
release; 2026-12-17: both macOS packages too (since Oracle 0.1.19). Static
half: the three packaging workflows fire on the same tag push and upload with
if-no-files-found: error. Live half (--tag, optionally --draft): the GitHub
release of the tag carries all four packages and a complete SHA256SUMS.
Exit 0 judged and complete, 1 judged and something is missing, 2 no verdict.
Before 0.1.19 a tag's release had two platforms: it is not judged retroactively.
Plan: docs/plans/221-release-v0-1.md (registry 221.1); see the comment header.
"""

import argparse
import fnmatch
import json
import os
import pathlib
import re
import sys
import urllib.error
import urllib.request

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")

NAME = "check-release-platforms"
WORKFLOWS = ".github/workflows"
LINUX = "oracle-release-linux.yml"
WINDOWS = "windows-oracle-package.yml"
# The macOS packages, in a release since Oracle 0.1.19 (the owner's word
# of 2026-12-17: a release artifact, not the macOS experiment workflow).
MACOS_RUNNERS = {"arm64": "macos-15", "x86_64": "macos-15-intel"}
MACOS = "oracle-release-macos.yml"
PACKAGING = (LINUX, WINDOWS, MACOS)
# The chain that puts all archives and SHA256SUMS into ONE draft release and
# publishes only on this guard's green (scripts/release/oracle_release.py).
CHAIN = "oracle-release.yml"
CHAIN_SCRIPT = "oracle_release.py"
TAG_PREFIX = "oracle-v"
# Names the tag patterns have to cover: the guard must not pass on a filter
# that matches 0.1.x alone.
PROBES = ("oracle-v0.1.15", "oracle-v0.2.0", "oracle-v1.0.0")
API = "https://api.github.com"
REPO = "nv-lang/nova"
SUMS = "SHA256SUMS"
SUM_LINE = re.compile(r"^(?P<hash>[0-9a-fA-F]{64})[ \t]+\*?(?P<name>\S+)$")


class NoVerdict(Exception):
    """Nothing was established. Loud, exit 2, never a pass and never a FAIL."""


# ── network ────────────────────────────────────────────────────────────────

def token():
    for name in ("GH_TOKEN", "GITHUB_TOKEN"):
        value = os.environ.get(name, "")
        if value.strip():
            return value.strip()
    return None


def fetch(url, accept, timeout=30):
    """Body of a GET. Any failure is NoVerdict: the guard never guesses."""
    headers = {"Accept": accept, "User-Agent": NAME,
               "X-GitHub-Api-Version": "2022-11-28"}
    tok = token()
    if tok:
        headers["Authorization"] = "Bearer " + tok
    request = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return response.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as error:
        if error.code == 404:
            raise NoVerdict("GitHub answered 404 for %s" % url)
        if error.code in (401, 403):
            raise NoVerdict("GitHub refused the request (HTTP %d): no token, a token "
                            "without rights, or the rate limit -- %s" % (error.code, url))
        raise NoVerdict("GitHub answered HTTP %d for %s" % (error.code, url))
    except urllib.error.URLError as error:
        raise NoVerdict("no answer from GitHub (%s): %s" % (error.reason, url))
    except OSError as error:
        raise NoVerdict("cannot reach GitHub (%s): %s" % (error, url))


def fetch_json(url):
    body = fetch(url, "application/vnd.github+json")
    try:
        return json.loads(body)
    except ValueError:
        raise NoVerdict("GitHub returned something that is not JSON: %s" % url)


# ── static half ────────────────────────────────────────────────────────────

def strip_comment(line):
    """The line without a `#` comment. A `#` inside quotes is not a comment."""
    out, quote = [], None
    for char in line:
        if quote:
            if char == quote:
                quote = None
        elif char in "'\"":
            quote = char
        elif char == "#":
            break
        out.append(char)
    return "".join(out)


def items(value):
    """Patterns of a `tags:` value: inline list, single name, or `- name` lines."""
    value = value.strip()
    if value.startswith("["):
        inner = value.strip("[]")
        return [v.strip().strip("'\"") for v in inner.split(",") if v.strip()]
    if value:
        return [value.strip("'\"")]
    return []


def triggers(text):
    """(tag patterns of the push trigger, fires by workflow_dispatch)."""
    lines = [strip_comment(line).rstrip() for line in text.replace("\r\n", "\n").split("\n")]
    start = next((i for i, line in enumerate(lines) if re.match(r"^(on|\"on\"|'on')\s*:\s*$", line)), None)
    if start is None:
        return None, False
    patterns, dispatch, section, tags_open = [], False, None, False
    for line in lines[start + 1:]:
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip())
        if indent == 0:
            break                                   # the next top-level key
        body = line.strip()
        if indent == 2:
            section, tags_open = body.rstrip(":"), False
            if section == "workflow_dispatch" and body.endswith(":"):
                dispatch = True
        elif section == "push" and re.match(r"tags\s*:", body):
            tags_open = True
            patterns += items(body.split(":", 1)[1])
        elif tags_open and body.startswith("- "):
            if indent <= 4:                         # back to the level of `tags:`
                tags_open = False
                section = None if indent == 2 else section
                continue
            patterns += items(body[2:])
        elif tags_open and indent <= 6:
            tags_open = False                       # a sibling key under `push`
    return patterns, dispatch


def upload_steps(text):
    """For every upload-artifact step: does it carry if-no-files-found: error?

    A step is its `uses:` key and every line indented deeper than that key.
    The first line back at the key's level, or a new `- item` there, ends it.
    """
    lines = [strip_comment(line).rstrip() for line in text.replace("\r\n", "\n").split("\n")]
    steps = []
    for i, line in enumerate(lines):
        if not re.match(r"^\s*-?\s*uses\s*:\s*actions/upload-artifact@", line):
            continue
        body = line.lstrip()
        key_indent = len(line) - len(line.lstrip()) + (2 if body.startswith("- ") else 0)
        strict = False
        for other in lines[i + 1:]:
            if not other.strip():
                continue
            indent = len(other) - len(other.lstrip())
            if indent < key_indent or (indent == key_indent and other.lstrip().startswith("- ")):
                break
            found = re.match(r"^\s*if-no-files-found\s*:\s*(.*?)\s*$", other)
            if found:
                strict = found.group(1).strip("\'\"") == "error"
                break
        steps.append((i + 1, strict))
    return steps


def children(lines, key, value=""):
    """Indented block under an exact key at the current level (two-space YAML)."""
    for i, line in enumerate(lines):
        if line == key + ":" + value:
            result = []
            for child in lines[i + 1:]:
                if not child.strip():
                    continue
                if not child.startswith("  "):
                    break
                result.append(child[2:])
            return result
    return []


def rows(lines):
    """Block list items, with the leading dash removed."""
    groups = []
    for line in lines:
        if line.startswith("- "):
            groups.append([line[2:]])
        elif groups and line.startswith("  "):
            groups[-1].append(line[2:])
    return groups


def fields(lines):
    return {key: value.strip().strip("'\"") for line in lines if not line.startswith(" ")
            for key, sep, value in [line.partition(":")] if sep}


def artifact_inputs(job, action):
    for step in rows(children(job, "steps")):
        if fields(step).get("uses", "").startswith("actions/" + action + "@"):
            yield children(step, "with")


def judge_macos(text):
    problems = []
    lines = [strip_comment(line).rstrip() for line in text.splitlines()]
    if fields(lines).get("name") != MACOS[:-4]:
        problems.append("%s: expected workflow name %s" % (MACOS, MACOS[:-4]))
    jobs = children(lines, "jobs")
    job = next((children(jobs, key) for key in fields(jobs)
                if "strategy" in fields(children(jobs, key))), [])
    matrix = children(children(job, "strategy"), "matrix")
    pairs = [fields(row) for row in rows(children(matrix, "include"))]
    if (set(fields(matrix)) != {"include"} or len(pairs) != len(MACOS_RUNNERS)
            or any({"arch": arch, "runner": runner} not in pairs
                   for arch, runner in MACOS_RUNNERS.items())):
        problems.append("%s: package matrix.include must pair arm64 with macos-15 "
                        "and x86_64 with macos-15-intel" % MACOS)
    if fields(job).get("runs-on") != "${{ matrix.runner }}":
        problems.append("%s: expected runs-on: ${{ matrix.runner }}" % MACOS)
    name = "macos-${{ matrix.arch }}-${{ github.sha }}"
    archive = "dist/macos-oracle/nova-oracle-*-macos-${{ matrix.arch }}.tar.gz"
    if not any(fields(inputs).get("name") == name
               and fields(inputs).get("if-no-files-found") == "error"
               and {archive, archive + ".sha256"} <= set(children(inputs, "path", " |"))
               for inputs in artifact_inputs(job, "upload-artifact")):
        problems.append("%s: expected strict upload of %s and its .sha256 as %s" % (MACOS, archive, name))
    return problems


def judge_chain(root):
    """The release chain builds a guarded draft without publishing it."""
    problems, facts = [], []
    path = root / WORKFLOWS / CHAIN
    if not path.is_file():
        return ["%s: no such workflow -- the assets are attached by hand" % CHAIN], facts
    lines = [strip_comment(line).rstrip() for line in path.read_text(encoding="utf-8", errors="replace")
             .replace("\r\n", "\n").split("\n")]
    text = "\n".join(lines)
    names = []
    found = re.search(r"^\s*workflows\s*:\s*(.*)$", text, re.MULTILINE)
    if found:
        names = items(found.group(1))
        block = re.search(r"^\s*workflows\s*:\s*\n((?:^[ \t]+- .*\n?)+)", text, re.MULTILINE)
        if block:
            names = [v.strip().strip("'\"") for v in re.findall(r"^\s*-\s*(.+?)\s*$", block.group(1), re.MULTILINE)]
    jobs = children(lines, "jobs")
    job = next((children(jobs, key) for key in fields(jobs)
                if any(CHAIN_SCRIPT + " attach" in line for line in children(jobs, key))), [])
    downloads = [fields(inputs) for inputs in artifact_inputs(job, "download-artifact")]
    for arch in MACOS_RUNNERS:
        name = "macos-%s-${{ github.event.workflow_run.head_sha }}" % arch
        if not any(step.get("name") == name and step.get("run-id") == "${{ steps.runs.outputs.macos }}"
                   and step.get("path") == "dist/macos-" + arch for step in downloads):
            problems.append("%s: expected download of %s from steps.runs.outputs.macos "
                            "into dist/macos-%s" % (CHAIN, name, arch))
    wanted = [w[:-4] for w in PACKAGING]
    deaf = [name for name in wanted if name not in names]
    if deaf:
        problems.append("%s: does not start on the completion of %s -- their archives never "
                        "reach the release" % (CHAIN, ", ".join(deaf)))
    if not re.search(r"^permissions\s*:\s*\n(?:[ \t]+[^\n]*\n)*?[ \t]+contents\s*:\s*['\"]?write\b", text, re.MULTILINE):
        problems.append("%s: no `permissions: contents: write` -- the job cannot build the draft "
                        "release" % CHAIN)
    attach = re.search(r"^.*%s\s+attach\b[^\n]*$" % re.escape(CHAIN_SCRIPT), text, re.MULTILINE)
    if not attach:
        problems.append("%s: no `%s attach` step -- the guarded draft is not built" %
                        (CHAIN, CHAIN_SCRIPT))
    elif "--source-sha" not in attach.group(0):
        problems.append("%s: attach does not bind the packaging source SHA" % CHAIN)
    if re.search(r"^\s*[^#\n]*--publish\b", text, re.MULTILINE):
        problems.append("%s: tag-triggered workflow must leave a draft for controlled publication" % CHAIN)
    facts.append("%s: starts on %s, contents: write" % (CHAIN[:-4], ", ".join(names) or "nothing"))
    return problems, facts


def judge_static(root):
    problems, facts = [], []
    triggers_by_file = {}
    for name in PACKAGING:
        path = root / WORKFLOWS / name
        if not path.is_file():
            problems.append("%s: no such workflow" % name)
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        patterns, dispatch = triggers(text)
        if patterns is None:
            problems.append("%s: no `on:` block found" % name)
        else:
            triggers_by_file[name] = patterns
            uncovered = [probe for probe in PROBES if not any(fnmatch.fnmatchcase(probe, p) for p in patterns)]
            if not patterns:
                problems.append("%s: no `push: tags:` -- does not start on a tag" % name)
            elif uncovered:
                problems.append("%s: tag patterns %s do not cover %s"
                                % (name, patterns, ", ".join(uncovered)))
        if name == MACOS:
            problems += judge_macos(text)
        steps = upload_steps(text)
        if not steps:
            problems.append("%s: no actions/upload-artifact step" % name)
        for number, strict in steps:
            if not strict:
                problems.append("%s:%d: upload-artifact without `if-no-files-found: error`"
                                % (name, number))
        facts.append("%s: tags %s, dispatch %s, %d upload step(s)"
                     % (name.replace(".yml", ""), patterns, "yes" if dispatch else "no", len(steps)))
    chain_problems, chain_facts = judge_chain(root)
    problems += chain_problems
    facts += chain_facts
    for name in PACKAGING[1:]:
        if len(triggers_by_file) == len(PACKAGING) and set(triggers_by_file[LINUX]) != set(triggers_by_file[name]):
            problems.append("%s and %s fire on different tags: %s vs %s"
                            % (LINUX, name, sorted(triggers_by_file[LINUX]), sorted(triggers_by_file[name])))
    return problems, facts


# ── live half ──────────────────────────────────────────────────────────────

def release_for(tag, draft):
    if draft:
        tok = token()
        if not tok:
            raise NoVerdict("a draft release is visible only with a token "
                            "(GH_TOKEN or GITHUB_TOKEN)")
        releases = fetch_json("%s/repos/%s/releases?per_page=100" % (API, REPO))
        if not isinstance(releases, list):
            raise NoVerdict("GitHub returned no release list for the drafts")
        found = [r for r in releases if r.get("draft") and r.get("tag_name") == tag]
        if not found:
            raise NoVerdict("no draft release with tag %s (a published one is "
                            "not a draft; run without --draft)" % tag)
        return max(found, key=lambda r: r.get("id") or 0)
    release = fetch_json("%s/repos/%s/releases/tags/%s" % (API, REPO, tag))
    if not isinstance(release, dict) or "assets" not in release:
        raise NoVerdict("GitHub returned no release for tag %s" % tag)
    if release.get("draft"):
        # The by-tag endpoint does not answer with a draft; this holds the line
        # for a transport that does.
        raise NoVerdict("the release of %s is a draft; run with --draft" % tag)
    return release


def sums_of(release, asset):
    """Lines of SHA256SUMS: the published file, or the draft's asset by API url."""
    if not release.get("draft") and asset.get("browser_download_url"):
        return fetch(asset["browser_download_url"], "application/octet-stream")
    if not token():
        raise NoVerdict("SHA256SUMS of a draft needs a token")
    return fetch(asset["url"], "application/octet-stream")


def judge_release(release, download):
    """Problems and facts of one release; `download(asset)` returns SHA256SUMS."""
    problems, facts = [], []
    tag = release.get("tag_name") or "?"
    if not tag.startswith(TAG_PREFIX):
        problems.append("release is on tag %s, not %s*" % (tag, TAG_PREFIX))
    version = tag[len(TAG_PREFIX):]
    assets = release.get("assets") or []
    names = [a.get("name") for a in assets if a.get("name")]
    expected = ["nova-oracle-%s-linux-x86_64.tar.gz" % version,
                "nova-oracle-%s-windows-x86_64.zip" % version,
                SUMS]
    expected.extend("nova-oracle-%s-macos-%s.tar.gz" % (version, arch) for arch in MACOS_RUNNERS)
    missing = [name for name in expected if name not in names]
    for name in missing:
        where = "the release" if not release.get("draft") else "the draft"
        problems.append("%s has no %s" % (where, name))
    listed = {}
    if SUMS in names:
        try:
            body = download(next(a for a in assets if a.get("name") == SUMS))
        except NoVerdict as error:
            raise NoVerdict("cannot read %s: %s" % (SUMS, error))
        for number, raw in enumerate(body.replace("\r\n", "\n").split("\n"), 1):
            line = raw.strip()
            if not line:
                continue
            match = SUM_LINE.match(line)
            if not match:
                problems.append("%s:%d: not a `sha256  name` line: %s" % (SUMS, number, line[:60]))
                continue
            listed[match.group("name")] = (match.group("hash").lower(), number)
        for name, (digest, number) in sorted(listed.items()):
            if name not in names:
                problems.append("%s:%d names %s, which is not an asset" % (SUMS, number, name))
        for name in names:
            if name != SUMS and name not in listed:
                problems.append("%s is an asset but is not in %s" % (name, SUMS))
        digests = {a.get("name"): (a.get("digest") or "").removeprefix("sha256:").lower()
                   for a in assets if a.get("name")}
        for name, (digest, number) in sorted(listed.items()):
            if digests.get(name) and digests[name] != digest:
                problems.append("%s:%d: hash %s, GitHub's digest of the asset %s"
                                % (SUMS, number, digest[:12], digests[name][:12]))
    facts.append("assets: %s" % (", ".join(names) if names else "none"))
    facts.append("%s: %d line(s)" % (SUMS, len(listed)))
    return problems, facts


# ── entry ──────────────────────────────────────────────────────────────────

def main():
    parser = argparse.ArgumentParser(prog=NAME, add_help=True)
    parser.add_argument("root", nargs="?", default=".")
    parser.add_argument("--root", dest="root_opt")
    parser.add_argument("--tag")
    parser.add_argument("--draft", action="store_true")
    args = parser.parse_args()
    root = pathlib.Path(args.root_opt or args.root).resolve()

    if not args.tag:
        problems, facts = judge_static(root)
        for fact in facts:
            print("  %s" % fact)
        if problems:
            for problem in problems:
                print("%s: FAIL -- %s" % (NAME, problem), file=sys.stderr)
            print("%s: FAIL -- a packaging workflow lets a release ship without one "
                  "of the three platforms" % NAME, file=sys.stderr)
            return 1
        print("%s ok: the three packaging workflows fire on the same tag push and upload "
              "with if-no-files-found: error; the release chain listens to all of them, may "
              "write the guarded draft through %s without automatic publication"
              % (NAME, CHAIN_SCRIPT))
        return 0

    if not re.match(r"^%s\d+\.\d+\.\d+$" % TAG_PREFIX, args.tag):
        print("%s: no verdict -- '%s' is not an %sX.Y.Z tag" % (NAME, args.tag, TAG_PREFIX),
              file=sys.stderr)
        return 2
    try:
        release = release_for(args.tag, args.draft)
        problems, facts = judge_release(release, lambda asset: sums_of(release, asset))
    except NoVerdict as error:
        print("%s: no verdict for %s%s -- %s" % (NAME, args.tag, " (draft)" if args.draft else "",
                                                 error), file=sys.stderr)
        print("%s: no verdict -- nothing was established; this is neither a pass nor a FAIL"
              % NAME, file=sys.stderr)
        return 2
    state = "draft" if release.get("draft") else "release"
    for fact in facts:
        print("  %s" % fact)
    if problems:
        for problem in problems:
            print("%s: FAIL -- %s" % (NAME, problem), file=sys.stderr)
        print("%s: FAIL -- the %s of %s is not released on all three platforms"
              % (NAME, state, args.tag), file=sys.stderr)
        return 1
    print("%s ok: the %s of %s carries Linux, Windows and both macOS packages (arm64, x86_64) "
          "and a complete %s" % (NAME, state, args.tag, SUMS))
    return 0


if __name__ == "__main__":
    sys.exit(main())
