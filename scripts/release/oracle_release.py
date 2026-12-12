#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# scripts/release/oracle_release.py -- the release chain: both archives plus a
# common SHA256SUMS into ONE draft GitHub release, the guard on the REAL draft,
# and publication only when the guard is green.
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
# HOW THE CHAIN MEETS (.github/workflows/oracle-release.yml). The two
# packaging workflows end at different times, and GitHub Actions has no
# `needs` across workflows. Three ways were considered:
#   * a workflow on the tag push that waits for both runs: it would wait for
#     the two of them, up to two hours of a runner doing nothing;
#   * one orchestrator calling both as reusable workflows with a job that
#     `needs` them: the native answer, but it moves the tag triggers out of
#     the packaging workflows, and the guard's static half judges exactly
#     those triggers;
#   * CHOSEN: a third workflow on `workflow_run` of both packaging workflows.
#     It starts when either of them completes. Its one job finds the sibling
#     run of the same commit and waits only for that one: whoever finishes
#     last proceeds at once, and the other instance is cancelled by the
#     concurrency group keyed by the commit. The job is idempotent for the
#     case the cancellation catches it mid-way: it reuses the draft of the
#     tag and replaces every asset it owns before uploading.
# The build steps of the packaging workflows are not touched.
#
# WHAT IT DOES, in order (`attach`):
#   1. the three archives are on disk: nova-oracle-<ver>-linux-x86_64.tar.gz,
#      nova-oracle-<ver>-windows-x86_64.zip, nova-oracle-<ver>-src.tar.gz;
#   2. find the draft release of the tag, or create one (draft, prerelease);
#   3. upload the three archives, replacing assets of the same names;
#   4. SHA256SUMS from the bytes that were uploaded: the hash of each local
#      file, checked against what GitHub reports for the uploaded asset (its
#      digest, or at least its size). A mismatch stops the chain -- the sums
#      are computed from what is on the server, never from what was expected;
#   5. upload SHA256SUMS, replacing the old one;
#   6. the guard with --draft on this real draft: red -- exit 1, the draft
#      stays for inspection, nothing is published. "No verdict" (2) stops the
#      chain the same way: what was not judged is not published;
#   7. with --publish: publish (prerelease stays true), then the guard once
#      more without --draft on the published release.
#
# RIGHTS. GitHub's own GITHUB_TOKEN of the workflow. The job that builds the
# draft needs `permissions: contents: write` (create the release, upload and
# delete assets) and `actions: read` (download the artifacts of the two
# packaging runs). The packaging workflows stay on `contents: read`. No other
# secret is involved.
#
# HOW TO RUN (the workflow does; by hand only for a rehearsal):
#   python3 scripts/release/oracle_release.py wait --repo R --sha S [--skip-run N]
#   python3 scripts/release/oracle_release.py attach --repo R --tag oracle-vX.Y.Z \
#       --dir dist/release [--publish]
# GITHUB_TOKEN is read from the environment.
#
# Exit: 0 -- done as asked; 1 -- the chain stopped and says why (a packaging
# run failed, an archive is missing, GitHub refused, or the guard was not
# green); 2 -- no verdict (no token, no answer).
#
# NOT MEASURED ON A REAL DRAFT: no draft release exists to run this against;
# the first live measurement is the 0.1.15 draft. Selftest, on a stub:
# scripts/guards/selftest/test-oracle-release.py.
"""Release chain for oracle-v* tags: both archives and a common SHA256SUMS into
one draft release, the release-platforms guard on the real draft, publication
only on green. Plan: docs/plans/221-release-v0-1.md, registry 221.1 No.2192;
the comment header says how the two packaging runs meet and what rights the
job needs."""

import argparse
import hashlib
import importlib.util
import json
import os
import pathlib
import re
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
GUARD = pathlib.Path(__file__).resolve().parents[1] / "guards" / "check-release-platforms.py"
TAG_PREFIX = "oracle-v"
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

POLL_SECONDS_OVERRIDE = None      # the selftest sets this; None means the constant


def token():
    value = os.environ.get("GITHUB_TOKEN", "").strip()
    if not value:
        raise NoVerdict("GITHUB_TOKEN is not set")
    return value


def api(method, path, body=None, accept="application/vnd.github+json", raw=None, content_type=None):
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
        detail = error.read().decode("utf-8", errors="replace").strip()
        raise Stopped("GitHub refused %s %s: HTTP %d %s" % (method, path, error.code, detail[:400]))
    except urllib.error.URLError as error:
        raise NoVerdict("no answer from GitHub (%s): %s %s" % (error.reason, method, path))
    except OSError as error:
        raise NoVerdict("cannot reach GitHub (%s): %s %s" % (error, method, path))
    return json.loads(text) if text.strip() else {}


def sleep(seconds):
    time.sleep(POLL_SECONDS_OVERRIDE if POLL_SECONDS_OVERRIDE is not None else seconds)


# ── wait: both packaging runs of this commit are complete and successful ───

def run_of(workflow, sha, event="push"):
    """The newest run of `workflow` for `sha`, or None."""
    runs = api("GET", "/repos/%s/actions/workflows/%s/runs?head_sha=%s&event=%s&per_page=5"
               % (REPO, workflow, sha, event))["workflow_runs"]
    return runs[0] if runs else None


def wait(repo, sha, skip_run=None):
    """Block until both packaging runs of `sha` completed; Stopped if one did not succeed."""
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


# ── attach: one draft, three archives, common sums, the guard, publication ─

def archives(version, directory):
    return [directory / ("nova-oracle-%s-linux-x86_64.tar.gz" % version),
            directory / ("nova-oracle-%s-windows-x86_64.zip" % version),
            directory / ("nova-oracle-%s-src.tar.gz" % version)]


def draft_of(tag):
    releases = api("GET", "/repos/%s/releases?per_page=100" % REPO)
    found = [r for r in releases if r.get("draft") and r.get("tag_name") == tag]
    return max(found, key=lambda r: r.get("id") or 0) if found else None


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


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


def attach(repo, tag, directory, publish, repo_root):
    global REPO
    REPO = repo
    version = tag[len(TAG_PREFIX):]
    files = archives(version, directory)
    missing = [str(p) for p in files if not p.is_file() or p.stat().st_size == 0]
    if missing:
        raise Stopped("archive(s) missing or empty, no draft is touched: %s" % ", ".join(missing))

    release = draft_of(tag)
    created = release is None
    if created:
        release = api("POST", "/repos/%s/releases" % REPO,
                      {"tag_name": tag, "name": tag, "draft": True, "prerelease": True})
        print("%s: draft release %s created for %s" % (NAME, release["id"], tag))
    else:
        print("%s: reusing draft release %s of %s" % (NAME, release["id"], tag))

    # Idempotent from here: every asset this chain owns is replaced.
    for stale in list(release.get("assets") or []):
        if stale.get("name") in [p.name for p in files] + [SUMS]:
            api("DELETE", "/repos/%s/releases/assets/%s" % (REPO, stale["id"]))
    release["assets"] = [a for a in (release.get("assets") or [])
                         if a.get("name") not in [p.name for p in files] + [SUMS]]

    sums = []
    for path in files:
        local = sha256(path)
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
    if not publish:
        print("%s ok: the draft of %s is complete and judged; publication not requested"
              % (NAME, tag))
        return
    api("PATCH", "/repos/%s/releases/%s" % (REPO, release["id"]), {"draft": False, "prerelease": True})
    print("%s: %s published as a prerelease" % (NAME, tag))
    code = guard(tag, False, repo_root)
    if code != 0:
        raise Stopped("%s is published, and the guard on the PUBLISHED release gave exit %d: "
                      "read its lines above" % (tag, code))
    print("%s ok: %s is published with both archives and a common %s, guard green on the "
          "published release" % (NAME, tag, SUMS))


PACKAGING = (LINUX_WORKFLOW, WINDOWS_WORKFLOW)
REPO = "nv-lang/nova"


def main():
    global REPO
    parser = argparse.ArgumentParser(prog=NAME)
    sub = parser.add_subparsers(dest="command", required=True)
    w = sub.add_parser("wait")
    w.add_argument("--repo", required=True)
    w.add_argument("--sha", required=True)
    a = sub.add_parser("attach")
    a.add_argument("--repo", required=True)
    a.add_argument("--tag", required=True)
    a.add_argument("--dir", required=True)
    a.add_argument("--publish", action="store_true")
    a.add_argument("--root", default=str(pathlib.Path(__file__).resolve().parents[2]))
    args = parser.parse_args()
    try:
        if args.command == "wait":
            runs = wait(args.repo, args.sha)
            for workflow, run in runs.items():
                print("%s=%s" % (workflow.replace(".yml", "").replace("-workflow", ""), run["id"]))
            print("%s ok: both packaging runs of %s completed successfully" % (NAME, args.sha[:9]))
            return 0
        if not re.match(r"^%s\d+\.\d+\.\d+$" % TAG_PREFIX, args.tag):
            raise Stopped("'%s' is not an %sX.Y.Z tag" % (args.tag, TAG_PREFIX))
        attach(args.repo, args.tag, pathlib.Path(args.dir), args.publish,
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
