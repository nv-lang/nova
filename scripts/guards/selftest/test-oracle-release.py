#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# test-oracle-release.py -- САМОТЕСТ скрипта цепочки релиза
# `scripts/release/oracle_release.py`.
#
# Почему обязателен (docs/plans/231-bug-cycle-exit.md §4в; реестр 221.1 №2192,
# слово владельца 2026-12-12: «both archives plus common SHA256SUMS, gate on
# real draft before publication»). Ограничение среды названо прямо: живого
# черновика релиза здесь НЕТ, и прогон `--draft` на настоящем черновике этим
# тестом не доказывается -- первый живой замер делает черновик 0.1.15.
#
# ЧТО ПОДСТАВЛЕНО и что нет. Подставлен только `urlopen`: и у скрипта, и у
# стража `check-release-platforms.py`, который скрипт запускает НАСТОЯЩИМ
# кодом в том же процессе -- он реально ходит в подставной API, реально
# скачивает SHA256SUMS черновика и реально судит ассеты. Скрипт реально
# кладёт байты во временный каталог, реально считает sha256 и реально
# отправляет их в подставной API, где они и хранятся. Проверяются свойства:
#   СБОРКА ЧЕРНОВИКА: четыре архива и исходники в одном черновике; SHA256SUMS
#     посчитан по байтам, которые ЛЕЖАТ на сервере; prerelease сохранён;
#     черновик с устаревшими ассетами переиспользуется, ассеты заменяются.
#   ПУБЛИКАЦИЯ: только по зелёному стражу; красный страж -- публикация не
#     происходит, черновик остаётся; «вердикта нет» -- то же; без --publish
#     черновик не публикуется.
#   ОСТАНОВКИ С ПРИЧИНОЙ: соседний прогон упал; соседний не завершился в
#     срок; архива нет; GitHub отказал (текст отказа в сообщении); хеш
#     загруженного не сошёлся с локальным.
#   ОЖИДАНИЕ: соседний прогон ещё идёт -- ждёт и продолжает.
#
# Запуск: python3 scripts/guards/selftest/test-oracle-release.py
# Выход: 0 -- скрипт исправен, 1 -- сломан (печатает, какое свойство упало).

import contextlib
import gzip
import hashlib
import importlib.util
import io
import json
import os
import pathlib
import re
import struct
import subprocess
import sys
import tarfile
import tempfile
import urllib.error
import zipfile

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")

HERE = pathlib.Path(__file__).resolve().parent
REPO_ROOT = HERE.parents[2]


def public(releases):
    """Releases as the API returns them: no stored bytes."""
    return [{**r, "assets": [{k: v for k, v in a.items() if not k.startswith("_")} for a in r["assets"]]}
            for r in releases]


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


chain = load("chain_under_test", REPO_ROOT / "scripts" / "release" / "oracle_release.py")
guard = load("guard_for_chain", chain.GUARD)

FAILED = 0
CASES = 0


def ok(text):
    global CASES
    CASES += 1
    print("  ok: %s" % text)


def bad(text):
    global CASES, FAILED
    CASES += 1
    FAILED = 1
    print("  ПРОВАЛ: %s" % text, file=sys.stderr)


class Reply:
    def __init__(self, body):
        self.body = body.encode("utf-8") if isinstance(body, str) else body

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False

    def read(self):
        return self.body


class Refused(urllib.error.HTTPError):
    """A refusal in the shape urlopen raises, so the guard's own handler sees it."""

    def __init__(self, code, body):
        urllib.error.HTTPError.__init__(self, "https://api.github.com/refused", code, "refused",
                                        None, io.BytesIO(body.encode("utf-8")))


REPO = "example/nova"
SHA = "0" * 39 + "1"
VER = "0.1.99"
TAG = "oracle-v" + VER
RUNTIME = "compiler-codegen/nova_rt"
SOURCES = {
    "nova-cli/Cargo.toml": f'version = "{VER}"\n'.encode(),
    "std/src/probe.nv": b"// std fixture\n",
    **{f"{RUNTIME}/{name}": b"/* runtime fixture */\n" for name in (
        "eventloop.c", "runq.h", "vela_runq.h", "libuv/include/uv.h",
        "libuv/src/win/core.c", "libuv/src/unix/core.c")},
    **{f"{RUNTIME}/{module}/README.md": b"vendor fixture\n"
       for module in ("gc", "libatomic_ops", "libuv")},
}
NOTES = ("# Nova Oracle %s (alpha)\n\nThis alpha fixes interrupted operations.\n\n## Fixed\n\n" % VER +
         "- An interrupted operation now completes its cleanup before the scope exits.\n\n" +
         "## Artifacts\n\nRun `sha256sum -c SHA256SUMS`.\n\n" +
         "[Full changelog](https://github.com/%s/compare/oracle-v0.1.98...%s)\n" % (REPO, TAG))


ABOUT = "A language with algebraic effects"
PAGE = ("[Oracle %s](https://github.com/nv-lang/nova/releases/tag/%s) `nova %s`\n"
        % (VER, TAG, VER)).encode()
PAGE_IDS = {name: hashlib.sha1(b"blob %d\0" % len(PAGE) + PAGE).hexdigest()
            for name in chain.PAGES}


def notes_root(content=NOTES, present=True, mutation=None):
    root = pathlib.Path(tempfile.mkdtemp(prefix="test-oracle-release-notes."))
    subprocess.run(["git", "init", "-q", str(root)], check=True)
    relative = pathlib.Path("docs/dev/oracle-release-notes-v%s.md" % VER)
    if present:
        path = root / relative
        path.parent.mkdir(parents=True)
        path.write_text(content, encoding="utf-8")
        files = [str(relative)]
    else:
        (root / "README.md").write_text("no notes\n", encoding="utf-8")
        files = ["README.md"]
    review = dict(tag=TAG, about=ABOUT, reviewed_by="test", decision="unchanged", pages=PAGE_IDS)
    if mutation == "stale":
        review["pages"] = PAGE_IDS.copy()
        old = PAGE + b"Download Oracle 0.1.98\n"
        review["pages"]["README.md"] = hashlib.sha1(b"blob %d\0" % len(old) + old).hexdigest()
    for name in chain.PAGES:
        page = old if mutation == "stale" and name == "README.md" else PAGE
        (root / name).write_bytes(page if mutation != name else b"changed\n")
        files.append(name)
    if mutation != "missing":
        record = root / ("docs/dev/github-pages-%s.json" % TAG)
        record.parent.mkdir(parents=True, exist_ok=True)
        if mutation == "tag":
            review["tag"] = "oracle-v0.1.98"
        record.write_text(json.dumps(review), encoding="utf-8")
        files.append(str(record.relative_to(root)))
    for name, data in SOURCES.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        files.append(name)
    subprocess.run(["git", "-C", str(root), "add", "--", *files], check=True)
    env = os.environ.copy()
    env.update(GIT_AUTHOR_NAME="release-test", GIT_AUTHOR_EMAIL="release-test@example.invalid",
               GIT_COMMITTER_NAME="release-test", GIT_COMMITTER_EMAIL="release-test@example.invalid")
    subprocess.run(["git", "-C", str(root), "commit", "-q", "-s", "-m", "test: versioned notes", "--only", "--", *files],
                   check=True, env=env)
    return root


NOTES_ROOT = notes_root()
SOURCE_SHA = subprocess.check_output(["git", "-C", str(NOTES_ROOT), "rev-parse", "HEAD"],
                                     text=True).strip()

def package(platform, members):
    prefix = f"nova-oracle-{VER}-{platform}/"
    result = io.BytesIO()
    if platform == "windows-x86_64":
        with zipfile.ZipFile(result, "w") as archive:
            for name, data in members.items():
                archive.writestr(prefix + name, data)
    else:
        with tarfile.open(fileobj=result, mode="w:gz") as archive:
            for name, data in members.items():
                entry = tarfile.TarInfo(prefix + name)
                entry.size = len(data)
                archive.addfile(entry, io.BytesIO(data))
    return result.getvalue()


def binary_members(platform):
    windows = platform == "windows-x86_64"
    members = {name: data for name, data in SOURCES.items() if name.startswith("std/")}
    for name, data in SOURCES.items():
        if name.startswith(RUNTIME + "/") and not (windows and "/src/unix/" in name):
            members[name.removeprefix("compiler-codegen/")] = data
    required = ("setup-env.ps1 gc/lib/gc.lib nova-lsp.exe migrate_d43.exe" if windows else
                "setup-env.sh gc/lib/libgc.a")
    for name in (required + " gc/include/gc.h LICENSE-MIT LICENSE-APACHE THIRD_PARTY/go-LICENSE").split():
        members[name] = b"fixture\n"
    # Minimal executable headers for the real file(1) architecture check.
    if windows:
        members["nova.exe"] = (b"MZ" + bytes(58) + struct.pack("<I", 64) + b"PE\0\0" +
                               struct.pack("<HHIIIHHH", 0x8664, 0, 0, 0, 0, 112, 2, 0x20b) + bytes(110))
        members["std/src/probe.nv"] = members["std/src/probe.nv"].replace(b"\n", b"\r\n")
    elif platform.startswith("macos-"):
        cpu, subtype = (0x100000C, 0) if platform == "macos-arm64" else (0x1000007, 3)
        members["nova"] = struct.pack("<8I", 0xFEEDFACF, cpu, subtype, 2, 0, 0, 0, 0)
    else:
        members["nova"] = (b"\x7fELF" + bytes([2, 1, 1]) + bytes(9) +
                           struct.pack("<HHI", 2, 62, 1) + bytes(40))
    return members


FILES = {
    f"nova-oracle-{VER}-{platform}.{extension}": package(platform, binary_members(platform))
    for platform, extension in (("linux-x86_64", "tar.gz"), ("windows-x86_64", "zip"),
                                ("macos-arm64", "tar.gz"), ("macos-x86_64", "tar.gz"))
}
SOURCE_ARCHIVE = f"nova-oracle-{VER}-src.tar.gz"
def source_tar(root):
    return subprocess.check_output(
        ["git", "-C", str(root), "archive", f"--prefix=nova-oracle-{VER}-src/", "HEAD"])


SOURCE_TAR = source_tar(NOTES_ROOT)
FILES[SOURCE_ARCHIVE] = gzip.compress(SOURCE_TAR)



class GitHub:
    description = ABOUT
    pages = PAGE_IDS
    """The part of the GitHub API the chain and the guard use, with a memory."""

    def __init__(self):
        self.releases = []
        self.next_id = 100
        self.runs = {chain.LINUX_WORKFLOW: [], chain.WINDOWS_WORKFLOW: [], chain.MACOS_WORKFLOW: []}
        self.log = []
        self.refuse = {}          # (method, url substring) -> (code, body)
        self.drop_upload = None   # an upload of this name succeeds but stores nothing
        self.uploads = 0
        self.refuse_release_list_after_uploads = False
        self.time = 0
        self.tag_target = SOURCE_SHA
        self.tag_type = "tag"

    def run(self, workflow, status, conclusion=None, event="push"):
        self.next_id += 1
        self.runs[workflow].append({"id": self.next_id, "status": status, "conclusion": conclusion,
                                    "head_sha": SHA, "event": event, "html_url": "https://ci/%d" % self.next_id})

    def __call__(self, request, timeout=None):
        import urllib.parse
        url = request.full_url
        parsed = urllib.parse.urlsplit(url)
        method = request.get_method()
        query = urllib.parse.parse_qs(parsed.query)
        authorized = request.get_header("Authorization") is not None
        for (m, piece), (code, body) in list(self.refuse.items()):
            if m == method and piece in url:
                raise Refused(code, body)
        body = request.data
        log = lambda note="": self.log.append("%s %s%s" % (method, parsed.path, note))  # noqa: E731

        if method == "GET" and parsed.path == "/repos/" + REPO:
            return Reply(json.dumps({"description": self.description}))
        if method == "GET" and parsed.path.endswith("/contents/"):
            return Reply(json.dumps([dict(name=k, sha=v, type="file") for k, v in self.pages.items()]))
        if method == "GET" and parsed.path.endswith("/git/ref/tags/" + TAG):
            return Reply(json.dumps({"ref": "refs/tags/" + TAG,
                                     "object": {"type": self.tag_type, "sha": "a" * 40}}))
        if method == "GET" and parsed.path.endswith("/git/tags/" + "a" * 40):
            return Reply(json.dumps({"object": {"type": "commit", "sha": self.tag_target}}))

        if "/actions/workflows/" in url and "/runs" in parsed.path:
            workflow = parsed.path.split("/workflows/")[1].split("/runs")[0]
            return Reply(json.dumps({"workflow_runs": self.runs.get(workflow, [])}))
        if method == "GET" and parsed.path.endswith("/releases"):
            if self.refuse_release_list_after_uploads and self.uploads >= 3:
                raise Refused(403, '{"message":"rate limit"}')
            return Reply(json.dumps(public(self.releases if authorized else
                                            [r for r in self.releases if not r["draft"]])))
        if method == "GET" and re.search(r"/releases/\d+$", parsed.path):
            release_id = int(parsed.path.rsplit("/", 1)[1])
            found = [r for r in self.releases if r["id"] == release_id]
            if not found:
                raise Refused(404, '{"message":"Not Found"}')
            return Reply(json.dumps(public(found)[0]))
        if method == "GET" and "/releases/tags/" in parsed.path:
            tag = parsed.path.split("/tags/")[1]
            found = [r for r in self.releases if r["tag_name"] == tag and not r["draft"]]
            if not found:
                raise Refused(404, '{"message":"Not Found"}')
            return Reply(json.dumps(public(found)[0]))
        if method == "POST" and parsed.path.endswith("/releases"):
            self.next_id += 1
            sent = json.loads(body)
            release = {"id": self.next_id, "tag_name": sent["tag_name"], "name": sent["name"],
                       "body": sent["body"], "draft": True, "prerelease": True, "assets": [],
                       "upload_url": "https://uploads.github.com/repos/%s/releases/%s/assets{?name,label}"
                                     % (REPO, self.next_id)}
            self.releases.append(release)
            log(" -> draft %d" % release["id"])
            return Reply(json.dumps(release))
        if "/releases/assets/" in parsed.path and method == "DELETE":
            asset_id = int(parsed.path.rsplit("/", 1)[1])
            for release in self.releases:
                release["assets"] = [a for a in release["assets"] if a["id"] != asset_id]
            return Reply("")
        if parsed.netloc == "uploads.github.com" and method == "POST":
            release_id = int(parsed.path.split("/releases/")[1].split("/assets")[0])
            release = next(r for r in self.releases if r["id"] == release_id)
            name = query["name"][0]
            self.uploads += 1
            # The answer describes what was sent; a dropped upload is simply not stored.
            answer = {"id": 0, "name": name, "size": len(body), "state": "uploaded",
                      "digest": "sha256:" + hashlib.sha256(body).hexdigest()}
            if self.drop_upload != name:
                self.next_id += 1
                answer["id"] = self.next_id
                answer.update({
                    "url": "https://api.github.com/repos/%s/releases/assets/%d" % (REPO, self.next_id),
                    "browser_download_url": None if release["draft"] else "https://dl/%s" % name,
                    "_bytes": body})
                release["assets"].append(dict(answer))
            asset = answer
            return Reply(json.dumps({k: v for k, v in asset.items() if not k.startswith("_")}))
        if "/releases/assets/" in parsed.path and method == "GET":
            asset_id = int(parsed.path.rsplit("/", 1)[1])
            for release in self.releases:
                for asset in release["assets"]:
                    if asset["id"] == asset_id:
                        return Reply(asset["_bytes"])
            raise Refused(404, '{"message":"Not Found"}')
        if method == "PATCH" and "/releases/" in parsed.path:
            release_id = int(parsed.path.rsplit("/", 1)[1])
            release = next(r for r in self.releases if r["id"] == release_id)
            release.update(json.loads(body))
            log(" -> draft=%s prerelease=%s" % (release["draft"], release["prerelease"]))
            return Reply(json.dumps(public([release])[0]))
        raise AssertionError("неожиданный запрос: %s %s" % (method, url))


def with_stubs(gh, **overrides):
    chain.urllib.request.urlopen = gh
    guard.urllib.request.urlopen = gh
    os.environ["GITHUB_TOKEN"] = "selftest-token"
    saved = (chain.POLL_SECONDS_OVERRIDE, chain.WAIT_MINUTES)
    chain.POLL_SECONDS_OVERRIDE = overrides.get("poll", 0)
    chain.WAIT_MINUTES = overrides.get("wait_minutes", chain.WAIT_MINUTES)
    return saved


def restore(saved):
    chain.POLL_SECONDS_OVERRIDE, chain.WAIT_MINUTES = saved


def run(argv):
    out, err = io.StringIO(), io.StringIO()
    saved_argv, saved_out, saved_err = sys.argv, sys.stdout, sys.stderr
    sys.argv = [str(REPO_ROOT / "scripts" / "release" / "oracle_release.py")] + argv
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = chain.main()
    except Exception as error:                 # a broken chain must not break the test
        print("скрипт упал: %r" % (error,), file=sys.stderr)
        rc = "CRASH"
    finally:
        sys.argv, sys.stdout, sys.stderr = saved_argv, saved_out, saved_err
    return rc, out.getvalue(), err.getvalue()


def stage(tmp, root=NOTES_ROOT):
    directory = pathlib.Path(tmp) / "release"
    directory.mkdir(exist_ok=True)
    for name, data in FILES.items():
        if name == SOURCE_ARCHIVE and root != NOTES_ROOT:
            data = gzip.compress(source_tar(root))
        (directory / name).write_bytes(data)
        if "-macos-" in name or "-windows-" in name:
            (directory / (name + ".sha256")).write_bytes(
                ("%s  %s\n" % (hashlib.sha256(data).hexdigest(), name)).encode("ascii"))
    return directory


def fresh_runs(gh):
    gh.run(chain.LINUX_WORKFLOW, "completed", "success")
    gh.run(chain.WINDOWS_WORKFLOW, "completed", "success")
    gh.run(chain.MACOS_WORKFLOW, "completed", "success")


ATTACH = ["attach", "--repo", REPO, "--tag", TAG,
          "--source-sha", SOURCE_SHA, "--root", str(NOTES_ROOT)]
WAIT = ["wait", "--repo", REPO, "--sha", SHA]


def case(title, argv, expect_rc, needle, gh, tmp=None, in_text=None, staged=True, **overrides):
    """One run of the chain. `tmp` is staged with the five archives unless told not to."""
    saved = with_stubs(gh, **overrides)
    try:
        if tmp is None:
            directory = None                      # `wait` takes no --dir
        else:
            directory = str(stage(tmp) if staged else pathlib.Path(tmp) / "release")
        rc, out, err = run(argv + (["--dir", directory] if directory else []))
    finally:
        restore(saved)
    text = out + err
    good = rc == expect_rc and all(n in text for n in ([needle] if isinstance(needle, str) else needle))
    if in_text is not None:
        good = good and all(n in text for n in in_text)
    if good:
        ok("%s -- код %d" % (title, expect_rc))
    else:
        bad("%s: ожидался код %d и %r, получен код %s; вывод: %s" % (title, expect_rc, needle, rc, text.strip()[:600]))
    return rc, out, err


for mutation, needle in [("missing", "missing or empty"), ("tag", "incomplete GitHub"),
                         ("stale", "README.md must document"),
                         ("README.md", "review README.md"), ("CONTRIBUTING.md", "review CONTRIBUTING.md")]:
    gh = GitHub()
    root = notes_root(mutation=mutation)
    gh.tag_target = subprocess.check_output(["git", "-C", str(root), "rev-parse", "HEAD"], text=True).strip()
    case("review " + mutation, ATTACH[:5] + ["--source-sha", gh.tag_target, "--root", str(root)],
         1, needle, gh, tempfile.mkdtemp())
    if gh.releases:
        bad("invalid page review created a draft")

gh = GitHub()
gh.description = "changed"
case("About drift", ATTACH, 1, "GitHub About", gh, tempfile.mkdtemp())
gh = GitHub()
gh.pages = dict(PAGE_IDS, **{"SECURITY.md": "0" * 40})
case("default branch drift", ATTACH + ["--publish"], 1, "reviewed SECURITY.md", gh, tempfile.mkdtemp())
if not gh.releases or not gh.releases[0]["draft"]:
    bad("page drift must leave the release in draft")


def release_of(gh):
    return gh.releases[0] if gh.releases else None


def names(gh):
    return sorted(a["name"] for a in release_of(gh)["assets"]) if gh.releases else []


def sums_lines(gh):
    asset = next(a for a in release_of(gh)["assets"] if a["name"] == "SHA256SUMS")
    return asset["_bytes"].decode().splitlines()


def expect_still_draft(title, gh, gh_ok=True):
    release = release_of(gh)
    if release and release["draft"] and release["prerelease"] and not any("PATCH" in l for l in gh.log):
        ok("%s -- черновик остался, публикация не вызывалась" % title)
    else:
        bad("%s: черновик опубликован или потерян: %s; журнал %s" % (title, release and (release["draft"], release["prerelease"]), gh.log))


print("== сборка черновика ==")
gh = GitHub(); fresh_runs(gh)
tmp = tempfile.mkdtemp(prefix="test-oracle-release.")
rc, out, err = case("полная цепочка с публикацией", ATTACH + ["--publish"], 0, "published with all 5 archives", gh, tmp)
rel = release_of(gh)
if rc == 0 and rel and rel["draft"] is False and rel["prerelease"] is True and \
        rel["name"] == "Nova Oracle %s (alpha)" % VER and rel["body"] == NOTES.split("\n", 1)[1].strip() and \
        names(gh) == sorted(list(FILES) + ["SHA256SUMS"]):
    ok("опубликован один релиз: prerelease сохранён, три платформы + исходники и SHA256SUMS")
else:
    bad("релиз не таков, как ожидалось: %s %s" % (rel and (rel["draft"], rel["prerelease"]), names(gh)))
want = ["%s  %s" % (hashlib.sha256(data).hexdigest(), name) for name, data in FILES.items()]
if sums_lines(gh) == want:
    ok("SHA256SUMS посчитан по байтам, которые лежат на сервере")
else:
    bad("SHA256SUMS расходится с байтами на сервере: %s" % sums_lines(gh))

class PublishedTag(GitHub):
    """The published prerelease is outside the visible release page."""

    def __init__(self):
        super().__init__()
        self.writes = []
        self.page = []
        self.releases = [{"id": 8, "tag_name": TAG, "draft": False,
                          "prerelease": True, "assets": []}]

    def __call__(self, request, timeout=None):
        if request.get_method() != "GET":
            self.writes.append(request.get_method())
            raise Refused(403, "unexpected mutation")
        if "/releases?" in request.full_url:
            return Reply(json.dumps(self.page))
        return super().__call__(request, timeout)


for flags in ([], ["--publish"]):
    replay = PublishedTag()
    if flags:
        replay.page = [{"id": 9, "tag_name": TAG, "draft": True, "assets": []}]
    case("повтор опубликованного тега %s" % flags, ATTACH + flags, 1,
         "already published", replay, tmp)
    if replay.writes:
        bad("попытки записи: %s" % replay.writes)
    else:
        ok("опубликованный тег без попыток записи")

replay = PublishedTag()
replay.refuse[("GET", "/releases/tags/")] = (403, "lookup denied")
case("статус публикации неизвестен", ATTACH, 1, "lookup denied", replay, tmp)
if replay.writes:
    bad("запись после отказа проверки публикации")

# A rerun for an old tag must execute the workflow revision's guarded helper.
workflow = (REPO_ROOT / ".github/workflows/oracle-release.yml").read_text(encoding="utf-8")
steps = workflow.split("uses: actions/checkout@v4")
if (len(steps) == 3 and "ref: ${{ github.sha }}" in steps[1]
        and "ref: ${{ github.event.workflow_run.head_sha }}" in steps[2]
        and "path: tagged" in steps[2]
        and "python3 scripts/release/oracle_release.py wait " in steps[2]
        and re.search(r"python3 scripts/release/oracle_release.py attach .*--root tagged\b", steps[2])
        and "working-directory:" not in workflow):
    ok("старый тег даёт исходники, helper взят из ревизии workflow")
else:
    bad("workflow может выполнить старый helper из тега")


downloads = [step for step in workflow.split("      - name: ")
             if "uses: actions/download-artifact@" in step]
for arch in ("arm64", "x86_64"):
    required = {"name: macos-%s-${{ github.event.workflow_run.head_sha }}" % arch,
                "run-id: ${{ steps.runs.outputs.macos }}",
                "path: dist/macos-" + arch}
    if sum(required <= {line.strip() for line in step.splitlines()} for step in downloads) == 1:
        ok("macOS %s скачивается по SHA из общего прогона" % arch)
    else:
        bad("неверный источник артефакта macOS %s" % arch)


gh = GitHub(); fresh_runs(gh)
case("без --publish черновик не публикуется", ATTACH, 0, "publication not requested", gh, tempfile.mkdtemp(prefix="test-oracle-release."))
if release_of(gh) and release_of(gh)["draft"]:
    ok("без --publish релиз остаётся черновиком")
else:
    bad("без --publish релиз не черновик")

gh = GitHub(); fresh_runs(gh)
tmp = pathlib.Path(tempfile.mkdtemp(prefix="test-oracle-release."))
gh.next_id += 1
stale = [{"id": 7, "name": name, "state": "uploaded"} for name in list(FILES) + ["SHA256SUMS"]]
gh.releases.append({"id": gh.next_id, "tag_name": TAG, "draft": True, "prerelease": True, "assets": stale,
                    "upload_url": "https://uploads.github.com/repos/%s/releases/%d/assets{?name,label}" % (REPO, gh.next_id)})
case("черновик с устаревшими ассетами переиспользуется", ATTACH + ["--publish"], 0, "reusing draft release", gh, str(tmp))
if sorted(names(gh)) == sorted(list(FILES) + ["SHA256SUMS"]) and len(release_of(gh)["assets"]) == 6 and len(gh.releases) == 1:
    ok("устаревшие ассеты заменены, второго черновика нет")
else:
    bad("устаревшие ассеты не заменены: %s; черновиков %d" % (names(gh), len(gh.releases)))

print("== публикация только по зелёному стражу ==")
gh = GitHub(); fresh_runs(gh); gh.drop_upload = "nova-oracle-%s-windows-x86_64.zip" % VER
case("страж красен на черновике (Windows не лёг на сервер)", ATTACH + ["--publish"], 1,
     "the guard did not pass on the draft", gh, tempfile.mkdtemp(prefix="test-oracle-release."),
     in_text=["the draft has no nova-oracle-%s-windows-x86_64.zip" % VER])
expect_still_draft("страж красен", gh)

gh = GitHub(); fresh_runs(gh); gh.refuse_release_list_after_uploads = True
case("страж без вердикта на черновике", ATTACH + ["--publish"], 1, "(exit 2): nothing is published", gh,
     tempfile.mkdtemp(prefix="test-oracle-release."), in_text=["no verdict"])
expect_still_draft("страж без вердикта", gh)

print("== остановки с причиной ==")
for title, root, needle in [
    ("release notes missing", notes_root(present=False), "tracked release notes missing"),
    ("release notes empty", notes_root(content=""), "release notes title must be exactly"),
    ("release notes empty body", notes_root(content="# Nova Oracle %s (alpha)\n" % VER), "body is empty"),
    ("release notes wrong version", notes_root(content=NOTES.replace(VER, "0.1.98", 1)), "release notes title must be exactly"),
    ("release notes draft", notes_root(content="<!-- DRAFT -->\n" + NOTES), "still marked draft"),
    ("release notes other comment",
     notes_root(content=NOTES.replace("\n\n", "\n\n<!-- an owner note -->\n\n", 1)),
     "unpublished comment"),
]:
    gh = GitHub(); fresh_runs(gh)
    root_sha = subprocess.check_output(["git", "-C", str(root), "rev-parse", "HEAD"], text=True).strip()
    gh.tag_target = root_sha
    case(title, ATTACH[:5] + ["--source-sha", root_sha, "--root", str(root), "--publish"], 1, needle, gh,
         tempfile.mkdtemp(prefix="test-oracle-release."))
    if not gh.releases:
        ok(title + ": no draft or publication request")
    else:
        bad(title + ": a draft was created")

PINNED = ("# Nova Oracle %s (alpha)\n\n" % VER +
           "<!-- PLACEHOLDER LINKS: every blob permalink uses the zero SHA %s\n" % ("0" * 40) +
           "     because the oracle-v%s tag commit does not exist yet. -->\n\n" % VER +
           "See [the fix](https://github.com/%s/blob/%s/std/x.nv).\n\n" % (REPO, "0" * 40) +
           "Decided in D86 and kept in [D12](https://github.com/%s/blob/%s/spec/x.md).\n\n" % (REPO, "0" * 40) +
           NOTES.split("\n\n", 1)[1])
pinned_root = notes_root(content=PINNED)
decisions = pinned_root / "spec" / "decisions"
decisions.mkdir(parents=True)
(decisions / "01-philosophy.md").write_text('## D86. A heading\n\n<a name="current-d86"></a>\n', encoding="utf-8")
(decisions / "02-types.md").write_text('<a name="current-d12"></a>\n', encoding="utf-8")
test_env = os.environ.copy()
test_env.update(GIT_AUTHOR_NAME="release-test", GIT_AUTHOR_EMAIL="release-test@example.invalid",
                GIT_COMMITTER_NAME="release-test", GIT_COMMITTER_EMAIL="release-test@example.invalid")
subprocess.run(["git", "-C", str(pinned_root), "add", "--", "spec/decisions/01-philosophy.md",
                "spec/decisions/02-types.md"], check=True)
subprocess.run(["git", "-C", str(pinned_root), "commit", "-q", "--amend", "--no-edit"], check=True, env=test_env)
gh = GitHub(); fresh_runs(gh)
pinned_sha = subprocess.check_output(["git", "-C", str(pinned_root), "rev-parse", "HEAD"], text=True).strip()
gh.tag_target = pinned_sha
pinned_tmp = tempfile.mkdtemp(prefix="test-oracle-release.")
stage(pinned_tmp, pinned_root)
rc, _, _ = case("заметки с заглушкой", ATTACH[:5] + ["--source-sha", pinned_sha, "--root", str(pinned_root)], 0,
     "publication not requested", gh, pinned_tmp, staged=False)
draft = gh.releases[-1] if gh.releases else {}
want86 = "[D86](https://github.com/%s/blob/%s/spec/decisions/01-philosophy.md#current-d86)" % (REPO, pinned_sha)
if (rc == 0 and "blob/%s/" % pinned_sha in draft.get("body", "") and "PLACEHOLDER" not in draft.get("body", "")
        and want86 in draft.get("body", "") and draft.get("body", "").count("[D86]") == 1
        and "[D12](https://github.com/%s/blob/%s/spec/x.md)" % (REPO, pinned_sha) in draft.get("body", "")):
    ok("заметки с заглушкой: ссылки приколоты к SHA источника, комментарий снят, голое D86 связано с его блоком, D12 не тронуто")
else:
    bad("заметки с заглушкой: rc=%r, тело черновика %r" % (rc, draft.get("body", "")[:400]))


class WrongTitle(GitHub):
    def __call__(self, request, timeout=None):
        reply = GitHub.__call__(self, request, timeout)
        if request.get_method() == "POST" and request.full_url.endswith("/releases"):
            self.releases[-1]["name"] = "wrong title"
            return Reply(json.dumps(public([self.releases[-1]])[0]))
        return reply

gh = WrongTitle(); fresh_runs(gh)
case("server did not preserve release title", ATTACH + ["--publish"], 1,
     "draft metadata differs", gh, tempfile.mkdtemp(prefix="test-oracle-release."))
expect_still_draft("wrong title", gh)

class WrongBody(GitHub):
    def __call__(self, request, timeout=None):
        reply = GitHub.__call__(self, request, timeout)
        if request.get_method() == "POST" and request.full_url.endswith("/releases"):
            self.releases[-1]["body"] = "wrong body"
            return Reply(json.dumps(public([self.releases[-1]])[0]))
        return reply

gh = WrongBody(); fresh_runs(gh)
case("server did not preserve release body", ATTACH + ["--publish"], 1,
     "draft metadata differs", gh, tempfile.mkdtemp(prefix="test-oracle-release."))
expect_still_draft("wrong body", gh)

class IgnoresDraftPatch(GitHub):
    def __call__(self, request, timeout=None):
        reply = GitHub.__call__(self, request, timeout)
        if request.get_method() == "PATCH" and '"draft": true' in (request.data or b"").decode("utf-8").lower():
            self.releases[0]["body"] = "stale body"
            return Reply(json.dumps(public([self.releases[0]])[0]))
        return reply

gh = IgnoresDraftPatch(); fresh_runs(gh)
gh.next_id += 1
gh.releases.append({"id": gh.next_id, "tag_name": TAG, "name": "old title", "body": "old body",
                    "draft": True, "prerelease": True, "assets": [],
                    "upload_url": "https://uploads.github.com/repos/%s/releases/%d/assets{?name,label}" % (REPO, gh.next_id)})
case("existing draft did not retain patched body", ATTACH + ["--publish"], 1,
     "draft metadata differs", gh, tempfile.mkdtemp(prefix="test-oracle-release."))
if release_of(gh)["draft"] and not any("draft=False" in line for line in gh.log):
    ok("existing draft wrong body -- no publication request")
else:
    bad("existing draft wrong body -- publication request found")

class WrongPublished(GitHub):
    def __call__(self, request, timeout=None):
        reply = GitHub.__call__(self, request, timeout)
        if request.get_method() == "PATCH" and '"draft": false' in (request.data or b"").decode("utf-8").lower():
            self.releases[0]["body"] = "wrong published body"
            return Reply(json.dumps(public([self.releases[0]])[0]))
        return reply

gh = WrongPublished(); fresh_runs(gh)
case("published release metadata changed", ATTACH + ["--publish"], 1,
     "published release metadata differs", gh, tempfile.mkdtemp(prefix="test-oracle-release."))

gh = GitHub(); fresh_runs(gh)
gh.tag_target = "b" * 40
case("annotated tag targets another commit", ATTACH + ["--publish"], 1,
     "does not point to packaging source SHA", gh, tempfile.mkdtemp(prefix="test-oracle-release."))
if not gh.releases:
    ok("wrong tag target: no draft request")
else:
    bad("wrong tag target: draft was created")

gh = GitHub(); fresh_runs(gh)
gh.tag_type = "commit"
case("lightweight tag is rejected before draft", ATTACH + ["--publish"], 1,
     "is not an annotated tag", gh, tempfile.mkdtemp(prefix="test-oracle-release."))
if not gh.releases:
    ok("lightweight tag: no draft request")
else:
    bad("lightweight tag: draft was created")

other_root = notes_root(content=NOTES + "\n")
gh = GitHub(); fresh_runs(gh)
case("checked-out HEAD differs from packaging SHA", ATTACH[:-2] + ["--root", str(other_root), "--publish"], 1,
     "checked-out HEAD does not equal packaging source SHA", gh, tempfile.mkdtemp(prefix="test-oracle-release."))
if not gh.releases:
    ok("wrong HEAD: no draft request")
else:
    bad("wrong HEAD: draft was created")

gh = GitHub(); gh.run(chain.LINUX_WORKFLOW, "completed", "success"); gh.run(chain.WINDOWS_WORKFLOW, "completed", "failure")
gh.run(chain.MACOS_WORKFLOW, "completed", "success")   # a third run that never started would be waited for, as in life
case("соседний прогон упал", WAIT, 1, "ended with 'failure', not 'success'", gh)
if not any(l.startswith("POST") for l in gh.log):
    ok("после упавшего соседа черновик не создаётся")
else:
    bad("после упавшего соседа были запросы: %s" % gh.log)

# Третья платформа (macOS ARM64 и x86_64, с Oracle 0.1.19): её упавший прогон -- стоп цепочки.
gh = GitHub(); gh.run(chain.LINUX_WORKFLOW, "completed", "success"); gh.run(chain.WINDOWS_WORKFLOW, "completed", "success")
gh.run(chain.MACOS_WORKFLOW, "completed", "failure")
case("упал macOS-прогон", WAIT, 1, "oracle-release-macos.yml run", gh)
if not any(l.startswith("POST") for l in gh.log):
    ok("после упавшего macOS-прогона черновик не создаётся")
else:
    bad("после упавшего macOS-прогона были запросы: %s" % gh.log)

gh = GitHub(); gh.run(chain.LINUX_WORKFLOW, "completed", "success")
case("соседный прогон не завершился в срок", WAIT, 1, "gave up waiting", gh, wait_minutes=0)

gh = GitHub(); gh.run(chain.LINUX_WORKFLOW, "in_progress")
# Сосед должен ЗАВЕРШИТЬСЯ во время ожидания: подставка завершает его на
# третьем опросе, так что случай проверяет и само ожидание, и продолжение.
class Late(GitHub):
    polls = 0

    def __call__(self, request, timeout=None):
        if "/actions/workflows/" in request.full_url and request.method == "GET":
            self.polls += 1
            if self.polls == 3:
                self.runs[chain.WINDOWS_WORKFLOW][0].update(status="completed", conclusion="success")
        return GitHub.__call__(self, request, timeout)

gh = Late(); gh.run(chain.LINUX_WORKFLOW, "completed", "success"); gh.run(chain.WINDOWS_WORKFLOW, "in_progress")
gh.run(chain.MACOS_WORKFLOW, "completed", "success")
rc, out, err = case("соседный прогон ещё идёт: ждёт и продолжает", WAIT, 0, "all 3 packaging runs", gh, wait_minutes=5)
if not (rc == 0 and gh.polls >= 3):
    bad("соседний прогон не ждался: опросов %d" % gh.polls)

gh = GitHub(); fresh_runs(gh)
tmp = pathlib.Path(tempfile.mkdtemp(prefix="test-oracle-release."))
(tmp / "release").mkdir()
for name in list(FILES)[:2]:
    (tmp / "release" / name).write_bytes(FILES[name])
case("архива нет", ATTACH, 1, "archive(s) missing or empty", gh, str(tmp), staged=False)
if not gh.releases:
    ok("без архива черновик не создаётся")
else:
    bad("без архива создан черновик")

for platform, member, error in (
    ("linux-x86_64", "std/src/probe.nv", "std/src/probe.nv"),
    ("windows-x86_64", "nova_rt/eventloop.c", "runtime content mismatch"),
    ("macos-arm64", "nova_rt/libuv/src/win/core.c", "runtime inventory mismatch"),
    ("macos-x86_64", "std/src/probe.nv", "std/src/probe.nv"),
    ("src", None, "source archive commit does not match HEAD"),
):
    gh = GitHub()
    tmp = tempfile.mkdtemp()
    directory = stage(tmp)
    extension = "zip" if platform.startswith("windows") else "tar.gz"
    archive = directory / f"nova-oracle-{VER}-{platform}.{extension}"
    if platform == "src":
        mutated = gzip.compress(SOURCE_TAR.replace(SOURCE_SHA.encode(), SHA.encode(), 1))
    else:
        members = binary_members(platform)
        if "inventory" in error:
            del members[member]
        else:
            members[member] += b"changed\n"
        mutated = package(platform, members)
    archive.write_bytes(mutated)
    sidecar = archive.with_name(archive.name + ".sha256")
    if sidecar.exists():
        sidecar.write_text(f"{hashlib.sha256(mutated).hexdigest()}  {archive.name}\n", encoding="ascii")
    case(f"{platform}: rejects mutated package with matching checksums", ATTACH, 1, error,
         gh, tmp, staged=False, in_text=["archive verification failed"])
    if any(line.startswith(("POST", "PATCH", "DELETE")) for line in gh.log):
        bad("invalid package caused a draft write")

gh = GitHub()
tmp = tempfile.mkdtemp()
directory = stage(tmp)
(directory / "SHA256SUMS").write_text("stale manifest\n", encoding="ascii")
case("rejects stale SHA256SUMS", ATTACH, 1, "archive verification failed",
     gh, tmp, staged=False)
if gh.releases:
    bad("stale manifest created a draft")


class ChangedAfterVerification(GitHub):
    def __call__(self, request, timeout=None):
        if request.method == "POST" and request.full_url.endswith("/releases"):
            archive = directory / next(iter(FILES))
            archive.write_bytes(archive.read_bytes() + b"changed")
        return super().__call__(request, timeout)


gh = ChangedAfterVerification()
tmp = tempfile.mkdtemp()
directory = stage(tmp)
case("rejects changed upload bytes", ATTACH, 1, "changed after archive verification",
     gh, tmp, staged=False)
if not gh.releases or names(gh):
    bad("changed archive bytes were uploaded")


for arch, other in (("arm64", "x86_64"), ("x86_64", "arm64")):
    name = "nova-oracle-%s-macos-%s.tar.gz" % (VER, arch)
    peer = name.replace(arch, other)
    for fault in ("missing archive", "missing checksum", "wrong filename", "corrupt archive",
                  "corrupt checksum", "duplicate architecture"):
        gh = GitHub()
        tmp = tempfile.mkdtemp(prefix="test-oracle-release.")
        directory = stage(tmp)
        archive = directory / name
        checksum = directory / (name + ".sha256")
        error = "missing or invalid macOS checksum"
        if fault == "missing archive":
            archive.unlink()
            error = "archive(s) missing or empty"
        elif fault == "missing checksum":
            checksum.unlink()
        elif fault == "wrong filename":
            checksum.write_bytes(checksum.read_bytes().replace(name.encode(), peer.encode()))
        elif fault == "corrupt archive":
            archive.write_bytes(b"damaged")
        elif fault == "corrupt checksum":
            checksum.write_bytes(b"0" * 64 + checksum.read_bytes()[64:])
        else:
            archive.write_bytes(FILES[peer])
            checksum.write_bytes((directory / (peer + ".sha256")).read_bytes().replace(
                peer.encode(), name.encode()))
            error = "identical macOS archives"
        title = "macOS %s: %s" % (arch, fault)
        case(title, ATTACH + ["--publish"], 1, error, gh, tmp, staged=False)
        if gh.log or gh.releases:
            bad("%s: были запросы до проверки архивов" % title)
        else:
            ok("%s: остановка до обращения к GitHub" % title)

gh = GitHub(); fresh_runs(gh)
gh.refuse[("POST", "/releases")] = (403, '{"message":"Resource not accessible by integration"}')
case("GitHub отказал в создании релиза: текст отказа в сообщении", ATTACH, 1,
     ["HTTP 403", "Resource not accessible by integration"], gh, tempfile.mkdtemp(prefix="test-oracle-release."))

gh = GitHub(); fresh_runs(gh)
gh.refuse[("POST", "/releases")] = (404, '{"message":"Not Found"}')
case("GitHub отказал 404: текст отказа в сообщении", ATTACH, 1, ["HTTP 404", "Not Found"], gh,
     tempfile.mkdtemp(prefix="test-oracle-release."))

class Liar(GitHub):
    """The server reports a digest that is not the hash of what it was sent."""

    def __call__(self, request, timeout=None):
        reply = GitHub.__call__(self, request, timeout)
        if request.method == "POST" and "uploads.github.com" in request.full_url and \
                "windows" in request.full_url:
            body = json.loads(reply.body.decode())
            body["digest"] = "sha256:" + "f" * 64
            reply.body = json.dumps(body).encode()
        return reply

gh = Liar(); fresh_runs(gh)
case("хеш на сервере не сошёлся с локальным", ATTACH + ["--publish"], 1, "uploaded bytes hash to", gh,
     tempfile.mkdtemp(prefix="test-oracle-release."))
expect_still_draft("хеш не сошёлся", gh)

gh = GitHub(); fresh_runs(gh)
case("тег не того вида", ["attach", "--repo", REPO, "--tag", "v" + VER,
                         "--source-sha", SOURCE_SHA], 1, "is not an oracle-vX.Y.Z tag", gh,
     str(pathlib.Path(tempfile.mkdtemp(prefix="test-oracle-release."))))

gh = GitHub(); fresh_runs(gh)
saved_token = os.environ.pop("GITHUB_TOKEN", None)
try:
    rc, out, err = run(ATTACH + ["--dir", str(stage(tempfile.mkdtemp(prefix="test-oracle-release.")))])
finally:
    os.environ["GITHUB_TOKEN"] = "selftest-token"
if rc == 2 and "no verdict" in err and "GITHUB_TOKEN is not set" in err:
    ok("без токена -- вердикта нет, код 2")
else:
    bad("без токена: код %d, вывод %s" % (rc, (out + err).strip()[:300]))
CASES += 1

if FAILED == 0:
    print("селфтест oracle-release: " + str(CASES) + "/" + str(CASES) + " ok")
    sys.exit(0)
print("селфтест oracle-release: ЕСТЬ ПРОВАЛЫ", file=sys.stderr)
sys.exit(1)
