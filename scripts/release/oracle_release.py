#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# scripts/release/oracle_release.py -- the release chain: five archives plus a
# common SHA256SUMS and versioned notes into ONE draft GitHub release, the
# guard on the REAL draft, and optional controlled publication after review.
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# WHY. Registry 221.1 No.2192, owner's word 2026-12-12: "both archives plus
# common SHA256SUMS, gate on real draft before publication". Until now both
# packaging workflows uploaded Actions artifacts only and a hand attached the
# assets to the release (0.1.14 went through the API by hand). A property that
# depends on a hand is held by memory: 0.1.14 was published without the
# Windows package. The guard (scripts/guards/check-release-platforms.py) now
# refuses such a release; this script is the step that makes the release
# complete BEFORE the guard is asked.
#
# The release workflow waits for three packaging runs at one commit.
# Both macOS archives come from the same run, each with a shasum file.
#
# WHAT IT DOES, in order (`attach`):
#   1. the five archives and tracked notes of the tagged commit are present:
#      nova-oracle-<ver>-linux-x86_64.tar.gz,
#      nova-oracle-<ver>-windows-x86_64.zip,
#      nova-oracle-<ver>-macos-{arm64,x86_64}.tar.gz, nova-oracle-<ver>-src.tar.gz;
#   2. find the draft release of the tag, or create one (draft, prerelease);
#   3. upload the five archives, replacing assets of the same names;
#   4. SHA256SUMS from the bytes that were uploaded: the hash of each local
#      file, checked against what GitHub reports for the uploaded asset (its
#      digest, or at least its size). A mismatch stops the chain -- the sums
#      are computed from what is on the server, never from what was expected;
#   5. upload SHA256SUMS, replacing the old one;
#   6. the guard with --draft on this real draft: red -- exit 1, the draft
#      stays for inspection, nothing is published. "No verdict" (2) stops the
#      chain the same way: what was not judged is not published;
#   7. leave the reviewed draft unpublished. A separate, explicitly invoked
#      `attach --publish` after editorial/final-head review publishes it
#      (prerelease stays true), then checks the published release again.
#
# RIGHTS. GitHub's own GITHUB_TOKEN of the workflow. The job that builds the
# draft needs `permissions: contents: write` (create the release, upload and
# delete assets) and `actions: read` (download the artifacts of the three
# packaging runs). The packaging workflows stay on `contents: read`. No other
# secret is involved.
#
# HOW TO RUN (the workflow does; by hand only for a rehearsal):
#   python3 scripts/release/oracle_release.py wait --repo R --sha S [--skip-run N]
#   python3 scripts/release/oracle_release.py attach --repo R --tag oracle-vX.Y.Z \
#       --source-sha S --dir dist/release [--publish]
# `--publish` is never passed by the tag-triggered workflow.
# For the controlled publish, use the same tagged source checkout, full peeled
# commit SHA and downloaded archives after editorial review. The script
# rechecks the draft, assets and server metadata before changing `draft`.
# GITHUB_TOKEN is read from the environment.
#
# Exit: 0 -- done as asked; 1 -- the chain stopped and says why (a packaging
# run failed, an archive is missing, GitHub refused, or the guard was not
# green); 2 -- no verdict (no token, no answer).
#
# NOT MEASURED ON A REAL DRAFT: no draft release exists to run this against;
# the first live measurement is the 0.1.15 draft. Selftest, on a stub:
# scripts/guards/selftest/test-oracle-release.py.
"""Release chain for oracle-v* tags: five archives and a common SHA256SUMS into
one draft release, the release-platforms guard on the real draft, publication
only on green. Plan: docs/plans/221-release-v0-1.md, registry 221.1 No.2192;
the comment header says how the packaging runs meet and what rights the job
needs.

Since Oracle 0.1.19 a release carries three platforms: Linux, Windows and
macOS ARM64 and x86_64 (both built by
oracle-release-macos.yml). A tag whose macOS package did not build has no
draft: `wait` stops on any packaging run that is not green."""

import argparse
import hashlib
import importlib.util
import json
import os
import pathlib
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")

NAME = "oracle-release"
API = "https://api.github.com"
LINUX_WORKFLOW = "oracle-release-linux.yml"
WINDOWS_WORKFLOW = "windows-oracle-package.yml"
MACOS_WORKFLOW = "oracle-release-macos.yml"
GUARD = pathlib.Path(__file__).resolve().parents[1] / "guards" / "check-release-platforms.py"
NOTES_GUARD = pathlib.Path(__file__).resolve().parents[1] / "guards" / "check-release-note-links.py"
# The SHA a tracked note uses for a permalink written before its commit exists.
ZERO_SHA = "0" * 40
TAG_PREFIX = "oracle-v"
# A decision named in the notes and a Markdown link, to skip the names already linked.
BARE_DECISION = re.compile(r"(?<![\w/])D\d{2,4}(?![\w-])")
NOTES_LINK = re.compile(r"(?<!!)\[[^\[\]\n]+\]\([^\s)]+\)")
SUMS = "SHA256SUMS"
# How long `wait` lets the sibling run take: the packaging jobs are capped at
# 45 and 60 minutes, so this covers the slower one with a margin.
WAIT_MINUTES = 100
POLL_SECONDS = 30


class NoVerdict(Exception):
    """Nothing was established: no token, no answer."""


class Stopped(Exception):
    """The chain stopped, and the message says why."""


# ── transport ──────────────────────────────────────────────────────────────

NOT_FOUND = object()
POLL_SECONDS_OVERRIDE = None      # the selftest sets this; None means the constant


def token():
    value = os.environ.get("GITHUB_TOKEN", "").strip()
    if not value:
        raise NoVerdict("GITHUB_TOKEN is not set")
    return value


def api(method, path, body=None, accept="application/vnd.github+json", raw=None, content_type=None,
        missing_ok=False):
    """One call to the GitHub API. Refusals come back as Stopped with GitHub's words."""
    headers = {"Accept": accept, "User-Agent": NAME,
               "X-GitHub-Api-Version": "2022-11-28",
               "Authorization": "Bearer " + token()}
    data = None
    if body is not None:
        data = json.dumps(body).encode("utf-8")
        headers["Content-Type"] = "application/json"
    if raw is not None:
        data = raw
        headers["Content-Type"] = content_type or "application/octet-stream"
    url = path if path.startswith("https://") else API + path
    request = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=120) as response:
            text = response.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as error:
        if missing_ok and error.code == 404:
            return NOT_FOUND
        detail = error.read().decode("utf-8", errors="replace").strip()
        raise Stopped("GitHub refused %s %s: HTTP %d %s" % (method, path, error.code, detail[:400]))
    except urllib.error.URLError as error:
        raise NoVerdict("no answer from GitHub (%s): %s %s" % (error.reason, method, path))
    except OSError as error:
        raise NoVerdict("cannot reach GitHub (%s): %s %s" % (error, method, path))
    return json.loads(text) if text.strip() else {}


def sleep(seconds):
    time.sleep(POLL_SECONDS_OVERRIDE if POLL_SECONDS_OVERRIDE is not None else seconds)


# ── wait: every packaging run of this commit is complete and successful ──

def run_of(workflow, sha, event="push"):
    """The newest run of `workflow` for `sha`, or None."""
    runs = api("GET", "/repos/%s/actions/workflows/%s/runs?head_sha=%s&event=%s&per_page=5"
               % (REPO, workflow, sha, event))["workflow_runs"]
    return runs[0] if runs else None


def wait(repo, sha, skip_run=None):
    """Block until every packaging run of `sha` completed; Stopped if one did not succeed."""
    global REPO
    REPO = repo
    deadline = time.monotonic() + WAIT_MINUTES * 60
    runs, pending = {}, list(PACKAGING)
    while pending:
        for workflow in list(pending):
            run = run_of(workflow, sha)
            if run is None:
                continue                        # not started yet: keep waiting
            if run["status"] == "completed":
                runs[workflow] = run
                pending.remove(workflow)
        if pending:
            if time.monotonic() > deadline:
                raise Stopped("gave up waiting for %s of %s after %d minutes"
                              % (", ".join(pending), sha[:9], WAIT_MINUTES))
            sleep(POLL_SECONDS)
    for workflow, run in runs.items():
        if run["conclusion"] != "success":
            raise Stopped("%s run %s ended with '%s', not 'success': the release chain stops "
                          "here, no draft is made (%s)" % (workflow, run["id"], run["conclusion"],
                                                           run.get("html_url", "")))
    return runs


# ── attach: one draft, every archive, common sums, the guard, publication ─

def archives(version, directory):
    return [directory / ("nova-oracle-%s-linux-x86_64.tar.gz" % version),
            directory / ("nova-oracle-%s-windows-x86_64.zip" % version),
            directory / ("nova-oracle-%s-macos-arm64.tar.gz" % version),
            directory / ("nova-oracle-%s-macos-x86_64.tar.gz" % version),
            directory / ("nova-oracle-%s-src.tar.gz" % version)]


def draft_of(tag):
    releases = api("GET", "/repos/%s/releases?per_page=100" % REPO)
    # A published prerelease can be absent from the first page. Only the
    # tag endpoint's 404 permits proceeding, even when a draft was found.
    matching = [r for r in releases if r.get("tag_name") == tag]
    if (any(r.get("draft") is not True for r in matching) or
            api("GET", "/repos/%s/releases/tags/%s" % (REPO, tag), missing_ok=True) is not NOT_FOUND):
        raise Stopped("%s is already published; refusing to attach or publish again" % tag)
    return max(matching, key=lambda r: r.get("id") or 0) if matching else None


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def link_decisions(body, source_sha, repo_root, repo):
    """Link each bare decision name of the notes to its block at the source commit.

    The notes name a decision in a heading, as `D523`, before the block has a
    permalink. The notes guard asks that every such name be a link; the block is
    looked up in the tree the notes belong to. A name without a block is left as
    it is, and the guard stops on it."""
    spans = [m.span() for m in NOTES_LINK.finditer(body)]
    home = {}

    def link(match):
        if any(a <= match.start() < b for a, b in spans):
            return match.group(0)
        number = match.group(0)[1:]
        path = home.get(number, "")
        if not path:
            # The home of a decision is the one file with its heading; other files
            # may carry an anchor or a reference to it.
            found = subprocess.run(["git", "-C", str(repo_root), "grep", "-l", "-E",
                                    "^## D" + number + r"[ .]", source_sha, "--", "spec/decisions",
                                   ":!*history*", ":!*rejected*"],
                                   capture_output=True, text=True, check=False)
            files = sorted({line.split(":", 1)[1] for line in found.stdout.splitlines()
                            if ":" in line})
            if len(files) != 1:
                home[number] = ""
                return match.group(0)
            path = files[0]
            home[number] = path
        return "[%s](https://github.com/%s/blob/%s/%s#current-d%s)" % (
            match.group(0), repo, source_sha, path, number)

    return BARE_DECISION.sub(link, body)


def notes_for(tag, source_sha, repo_root, repo):
    """Read versioned notes from the verified immutable source commit."""
    version = tag[len(TAG_PREFIX):]
    relative = "docs/dev/oracle-release-notes-v%s.md" % version
    result = subprocess.run(["git", "-C", str(repo_root), "show", source_sha + ":" + relative],
                            capture_output=True, check=False)
    if result.returncode != 0:
        raise Stopped("tracked release notes missing at source commit: %s" % relative)
    try:
        content = result.stdout.decode("utf-8-sig")
    except UnicodeDecodeError:
        raise Stopped("release notes are not UTF-8: %s" % relative)
    heading = "# Nova Oracle %s (alpha)" % version
    lines = content.splitlines()
    titles = [line for line in lines if line.startswith("# ")]
    if titles != [heading]:
        raise Stopped("release notes title must be exactly '%s': %s" % (heading, relative))
    if re.search(r"<!--\s*DRAFT\b|\bTODO\b", content, re.IGNORECASE):
        raise Stopped("release notes still marked draft or TODO: %s" % relative)
    body = content.split(heading, 1)[1].strip()
    # The notes are frozen in the source commit before its SHA exists, so the
    # tracked text pins its permalinks with the zero SHA and says so in one
    # comment. Pin them to the source commit and drop that comment only.
    placeholder = re.compile(r"<!--\s*PLACEHOLDER LINKS:(?:(?!-->).)*-->", re.DOTALL)
    found = placeholder.search(body)
    if found and ZERO_SHA in found.group(0) and tag in found.group(0):
        body = placeholder.sub("", body, count=1).strip()
    body = body.replace(ZERO_SHA, source_sha)
    body = link_decisions(body, source_sha, repo_root, repo)
    if "<!--" in body:
        raise Stopped("release notes body contains an unpublished comment: %s" % relative)
    if len(body) < 80 or not re.search(r"(?m)^## (?:Upgrading|Changed|Fixed|Added|Known issues|Artifacts)\s*$", body):
        raise Stopped("release notes body is empty or lacks a release section: %s" % relative)
    spec = importlib.util.spec_from_file_location("release_note_links", NOTES_GUARD)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    problems = module.violations(body, repo, tag)
    if problems:
        raise Stopped("release notes links failed: %s" % "; ".join(problems))
    return heading[2:], body


def verify_source(repo, tag, source_sha, repo_root):
    """Bind checkout, all packaging runs and annotated tag before writes."""
    if not re.fullmatch(r"[0-9a-f]{40}", source_sha):
        raise Stopped("source SHA must be a full lowercase 40-hex commit ID")
    head = subprocess.run(["git", "-C", str(repo_root), "rev-parse", "HEAD"],
                          capture_output=True, text=True, check=False)
    if head.returncode != 0 or head.stdout.strip() != source_sha:
        raise Stopped("checked-out HEAD does not equal packaging source SHA %s" % source_sha)
    ref = api("GET", "/repos/%s/git/ref/tags/%s" % (repo, tag))
    obj = ref.get("object") or {}
    if obj.get("type") != "tag" or not re.fullmatch(r"[0-9a-f]{40}", obj.get("sha", "")):
        raise Stopped("release ref is missing or is not an annotated tag: %s" % tag)
    annotated = api("GET", "/repos/%s/git/tags/%s" % (repo, obj["sha"]))
    target = annotated.get("object") or {}
    if target.get("type") != "commit" or target.get("sha") != source_sha:
        raise Stopped("annotated tag %s does not point to packaging source SHA %s" %
                      (tag, source_sha))


PAGES = ("README.md", "README.ru.md", "CONTRIBUTING.md", "LICENSE",
         "LICENSE-APACHE", "LICENSE-MIT", "SECURITY.md")


def check_pages(root, tag, revision):
    """Read the review and pages from the same Git tree, never untracked files."""
    path = "docs/dev/github-pages-%s.json" % tag

    def read(name):
        result = subprocess.run(["git", "-C", str(root), "show", revision + ":" + name],
                                capture_output=True)
        if result.returncode or not result.stdout.strip():
            raise Stopped("missing or empty %s for %s" % (name, tag))
        return result.stdout

    try:
        review = json.loads(read(path))
    except ValueError as error:
        raise Stopped("invalid %s: %s" % (path, error))
    if (not isinstance(review, dict) or review.get("tag") != tag
            or not isinstance(review.get("pages"), dict)
            or any(not isinstance(review.get(k), str) or not review[k].strip()
                   for k in ("reviewed_by", "decision", "about"))):
        raise Stopped("incomplete GitHub page review in " + path)
    compiler, version = tag.split("-v")
    for name in PAGES:
        data = read(name)
        blob = hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()
        if review["pages"].get(name) != blob:
            raise Stopped("review %s again and update %s" % (name, path))
        if name.startswith("README"):
            link = "[%s %s](https://github.com/nv-lang/nova/releases/tag/%s)" % (
                compiler.capitalize(), version, tag)
            versions = re.findall(rb"(?:oracle-v|Oracle |\x60nova )(\d+\.\d+\.\d+)", data)
            if link.encode() not in data or (compiler == "oracle" and
                    (("`nova %s`" % version).encode() not in data or set(versions) != {version.encode()})):
                raise Stopped("%s must document %s and its download link" % (name, tag))
    print("%s ok: GitHub pages reviewed for %s" % (NAME, tag))
    return review


def check_live_pages(repo, review, publishing):
    base = "/repos/" + repo
    if api("GET", base).get("description") != review["about"]:
        raise Stopped("GitHub About differs from the reviewed description")
    if publishing:
        # GitHub's overview shows the default branch, which can differ from the tag.
        files = api("GET", base + "/contents/")
        live = {f["name"]: f["sha"] for f in files if f["type"] == "file"}
        for name in PAGES:
            if live.get(name) != review["pages"][name]:
                raise Stopped("GitHub default branch differs from reviewed " + name)


def checked_draft(release, tag, title, body):
    """The server's draft must contain the reviewed metadata before publish."""
    if (release.get("tag_name") != tag or release.get("name") != title or
            release.get("body") != body or release.get("draft") is not True or
            release.get("prerelease") is not True):
        raise Stopped("draft metadata differs from the tracked versioned notes or title")


def checked_published(release, tag, title, body):
    if (release.get("tag_name") != tag or release.get("name") != title or
            release.get("body") != body or release.get("draft") is not False or
            release.get("prerelease") is not True):
        raise Stopped("published release metadata differs from the tagged notes or title")


GUARD_MODULE = None


def guard(tag, draft, repo_root):
    """The release-platforms guard on this very release; its exit code.

    The guard is loaded and run in THIS process, with its own main(): the
    selftest then puts one stub under both the chain and the guard, and the
    guard that is tested is the guard that runs. A first draft started it as
    a subprocess, which left the stub behind and asked the real GitHub.
    """
    global GUARD_MODULE
    if GUARD_MODULE is None:
        spec = importlib.util.spec_from_file_location("release_platforms_guard", GUARD)
        GUARD_MODULE = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(GUARD_MODULE)
    saved = sys.argv
    sys.argv = [str(GUARD), str(repo_root), "--tag", tag] + (["--draft"] if draft else [])
    try:
        return GUARD_MODULE.main()
    finally:
        sys.argv = saved


def attach(repo, tag, source_sha, directory, publish, repo_root):
    global REPO
    REPO = repo
    version = tag[len(TAG_PREFIX):]
    files = archives(version, directory)
    missing = [str(p) for p in files if not p.is_file() or p.stat().st_size == 0]
    if missing:
        raise Stopped("archive(s) missing or empty, no draft is touched: %s" % ", ".join(missing))

    # Bind each shasum record to its exact filename before touching a draft.
    hashes = {path: sha256(path) for path in files}
    macos_hashes = set()
    for path, digest in hashes.items():
        if "-macos-" not in path.name:
            continue
        checksum = path.with_name(path.name + ".sha256")
        expected = ("%s  %s\n" % (digest, path.name)).encode("ascii")
        if not checksum.is_file() or checksum.read_bytes() != expected:
            raise Stopped("missing or invalid macOS checksum: %s" % checksum.name)
        if digest in macos_hashes:
            raise Stopped("identical macOS archives for different architectures")
        macos_hashes.add(digest)

    verify_source(repo, tag, source_sha, repo_root)
    title, body = notes_for(tag, source_sha, repo_root, repo)
    review = check_pages(repo_root, tag, source_sha)
    check_live_pages(repo, review, False)

    release = draft_of(tag)
    created = release is None
    if created:
        release = api("POST", "/repos/%s/releases" % REPO,
                      {"tag_name": tag, "name": title, "body": body,
                       "draft": True, "prerelease": True})
        print("%s: draft release %s created for %s" % (NAME, release["id"], tag))
    else:
        print("%s: reusing draft release %s of %s" % (NAME, release["id"], tag))
        release = api("PATCH", "/repos/%s/releases/%s" % (REPO, release["id"]),
                      {"name": title, "body": body, "draft": True, "prerelease": True})

    checked_draft(release, tag, title, body)

    # Idempotent from here: every asset this chain owns is replaced.
    for stale in list(release.get("assets") or []):
        if stale.get("name") in [p.name for p in files] + [SUMS]:
            api("DELETE", "/repos/%s/releases/assets/%s" % (REPO, stale["id"]))
    release["assets"] = [a for a in (release.get("assets") or [])
                         if a.get("name") not in [p.name for p in files] + [SUMS]]

    sums = []
    for path in files:
        local = hashes[path]
        size = path.stat().st_size
        asset = api("POST", release["upload_url"].split("{")[0] + "?name=" + path.name,
                    raw=path.read_bytes())
        reported = (asset.get("digest") or "").removeprefix("sha256:").lower()
        if reported and reported != local:
            raise Stopped("%s: uploaded bytes hash to %s, the local file to %s -- the chain "
                          "stops, the draft is left for inspection" % (path.name, reported[:12], local[:12]))
        if asset.get("size") not in (None, size):
            raise Stopped("%s: GitHub holds %s bytes, the local file has %s"
                          % (path.name, asset.get("size"), size))
        sums.append("%s  %s\n" % (local, path.name))
    sums_path = directory / SUMS
    sums_path.write_text("".join(sums), encoding="utf-8", newline="\n")
    api("POST", release["upload_url"].split("{")[0] + "?name=" + SUMS, raw=sums_path.read_bytes())
    release["assets"] = release["assets"] + [{"name": p.name} for p in files] + [{"name": SUMS}]
    print("%s: draft carries %s and %s" % (NAME, ", ".join(p.name for p in files), SUMS))

    code = guard(tag, True, repo_root)
    if code != 0:
        raise Stopped("the guard did not pass on the draft of %s (exit %d): nothing is published, "
                      "the draft is left as it is for inspection" % (tag, code))
    checked_draft(api("GET", "/repos/%s/releases/%s" % (REPO, release["id"])),
                  tag, title, body)
    if not publish:
        print("%s ok: the draft of %s is complete and judged; publication not requested"
              % (NAME, tag))
        return
    check_live_pages(repo, review, True)
    checked_published(api("PATCH", "/repos/%s/releases/%s" % (REPO, release["id"]),
                          {"draft": False, "prerelease": True, "name": title, "body": body}),
                      tag, title, body)
    checked_published(api("GET", "/repos/%s/releases/%s" % (REPO, release["id"])),
                      tag, title, body)
    print("%s: %s published as a prerelease" % (NAME, tag))
    code = guard(tag, False, repo_root)
    if code != 0:
        raise Stopped("%s is published, and the guard on the PUBLISHED release gave exit %d: "
                      "read its lines above" % (tag, code))
    print("%s ok: %s is published with all %d archives and a common %s, guard green on the "
          "published release" % (NAME, tag, len(files), SUMS))


PACKAGING = (LINUX_WORKFLOW, WINDOWS_WORKFLOW, MACOS_WORKFLOW)
REPO = "nv-lang/nova"


def main():
    global REPO
    parser = argparse.ArgumentParser(prog=NAME)
    sub = parser.add_subparsers(dest="command", required=True)
    pages = sub.add_parser("pages", help="verify the committed GitHub page review")
    pages.add_argument("--tag", required=True)
    pages.add_argument("--root", default=".")
    remote = pages.add_mutually_exclusive_group()
    remote.add_argument("--live", metavar="OWNER/REPO")
    remote.add_argument("--about", metavar="OWNER/REPO")
    w = sub.add_parser("wait")
    w.add_argument("--repo", required=True)
    w.add_argument("--sha", required=True)
    a = sub.add_parser("attach")
    a.add_argument("--repo", required=True)
    a.add_argument("--tag", required=True)
    a.add_argument("--source-sha", required=True)
    a.add_argument("--dir", required=True)
    a.add_argument("--publish", action="store_true")
    a.add_argument("--root", default=str(pathlib.Path(__file__).resolve().parents[2]))
    args = parser.parse_args()
    try:
        if args.command == "pages":
            if not re.fullmatch(r"(oracle|carina)-v\d+\.\d+\.\d+", args.tag):
                raise Stopped("invalid compiler release tag")
            review = check_pages(args.root, args.tag, "HEAD")
            if args.live or args.about:
                check_live_pages(args.live or args.about, review, bool(args.live))
            return 0
        if args.command == "wait":
            runs = wait(args.repo, args.sha)
            for workflow, run in runs.items():
                print("%s=%s" % (workflow.replace(".yml", "").replace("-workflow", ""), run["id"]))
            print("%s ok: all %d packaging runs of %s completed successfully"
                  % (NAME, len(runs), args.sha[:9]))
            return 0
        if not re.match(r"^%s\d+\.\d+\.\d+$" % TAG_PREFIX, args.tag):
            raise Stopped("'%s' is not an %sX.Y.Z tag" % (args.tag, TAG_PREFIX))
        attach(args.repo, args.tag, args.source_sha, pathlib.Path(args.dir), args.publish,
               pathlib.Path(args.root).resolve())
        return 0
    except Stopped as error:
        print("%s: STOPPED -- %s" % (NAME, error), file=sys.stderr)
        return 1
    except NoVerdict as error:
        print("%s: no verdict -- %s" % (NAME, error), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
