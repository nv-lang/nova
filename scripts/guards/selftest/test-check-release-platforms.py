#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# test-check-release-platforms.py -- САМОТЕСТ стража `check-release-platforms.py`.
#
# Почему обязателен: правило владельца 2026-07-27, docs/plans/231-bug-cycle-exit.md
# §4в (страж без самотеста -- доверие на слово). Свидетельствует ОБА свойства
# (docs/plans/221-release-v0-1.md, реестр 221.1, запись check-release-platforms):
# ловит нарушение и не краснеет на законном случае.
#
# Сети нет: статическая половина судит СКРИПТОВАННОЕ дерево (четыре воркфлоу,
# которые пишет тест), живая -- подставной `urlopen`. Подставка стоит НИЖЕ
# стража, на уровне сокета: страж сам строит запрос, сам получает отказ и сам
# переводит его в «вердикта нет». Первая редакция теста подменяла функцию
# `fetch` стража -- и его разбор ошибок не исполнялся вовсе (Г10: подделка
# проверяла не тот предмет). Группы случаев:
#   СТАТИКА: полный набор зелёный; Windows-воркфлоу ручной -- красный;
#     if-no-files-found снят / warn -- красный с файлом и строкой; разные теги
#     -- красный; триггер в комментарии не считается; строчная запись списка
#     тегов читается; шаблон тегов только под 0.1.x -- красный; `path: |` перед if-no-files-found не рвёт шаг (ложная
#     краснота первой редакции стража); воркфлоу нет -- красный.
#   ЖИВОЙ: полный релиз зелёный; нет Windows-ассета -- красный; SHA256SUMS
#     неполон -- красный; SHA256SUMS называет несуществующий ассет -- красный;
#     хеш расходится с digest GitHub -- красный; черновик полный -- зелёный,
#     черновик без Windows -- красный; нет сети / нет релиза / черновик без
#     токена / --draft при одном опубликованном релизе -- код 2 «вердикта
#     нет», не 0 и не 1.
#
# Запуск: python3 scripts/guards/selftest/test-check-release-platforms.py
# Выход: 0 -- страж исправен, 1 -- страж сломан (печатает, какой случай упал).

import contextlib
import importlib.util
import io
import os
import pathlib
import sys
import tempfile
import urllib.error

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parents[2]
GUARD_PATH = REPO_ROOT / "scripts" / "guards" / "check-release-platforms.py"

spec = importlib.util.spec_from_file_location("guard_under_test", GUARD_PATH)
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)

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


def linux_wf(strict="error"):
    return """name: oracle-release-linux
on:
  push:
    tags: ['oracle-v*']
permissions:
  contents: read
jobs:
  package:
    runs-on: ubuntu-22.04
    steps:
      - run: ./build.sh
      - uses: actions/upload-artifact@v4
        with:
          name: linux
          path: dist/oracle/*.tar.gz
          if-no-files-found: %s
""" % strict


def packaging_wf(name, job, upload_path, trigger="tag", strict="error"):
    on = {"tag": "on:\n  push:\n    tags: ['oracle-v*']\n  workflow_dispatch:\n",
          "manual": "on:\n  workflow_dispatch:\n",
          "commented": "on:\n  # push:\n  #   tags: ['oracle-v*']\n  workflow_dispatch:\n",
          "block": "on:\n  push:\n    tags:\n      - 'oracle-v*'\n  workflow_dispatch:\n",
          "wide": "on:\n  push:\n    tags: ['oracle-v*', 'v*']\n  workflow_dispatch:\n",
          "narrow": "on:\n  push:\n    tags: ['oracle-v0.1.*']\n  workflow_dispatch:\n"}[trigger]
    return """name: %s
%spermissions:
  contents: read
jobs:
  %s:
    runs-on: runner
    steps:
      - run: build
      - uses: actions/upload-artifact@v4
        with:
          name: package
          path: |
            %s
          if-no-files-found: %s
""" % (name, on, job, upload_path, strict)


def windows_wf(trigger="tag", strict="error"):
    return packaging_wf("windows-oracle-package", "package-windows-oracle",
                        "dist/windows-oracle/nova-oracle-1-windows-x86_64.zip\n"
                        "            dist/windows-oracle/nova-oracle-1-windows-x86_64.zip.sha256",
                        trigger, strict)


def macos_wf(trigger="tag", strict="error"):
    archive = "dist/macos-oracle/nova-oracle-*-macos-${{ matrix.arch }}.tar.gz"
    wf = packaging_wf("oracle-release-macos", "package",
                      archive + "\n            " + archive + ".sha256", trigger, strict)
    return wf.replace("    runs-on: runner", """    strategy:
      fail-fast: false
      matrix:
        include:
          - runner: macos-15
            arch: arm64
          - runner: macos-15-intel
            arch: x86_64
    runs-on: ${{ matrix.runner }}""").replace(
        "name: package", "name: macos-${{ matrix.arch }}-${{ github.sha }}")


CHAIN_WF = """name: oracle-release
on:
  workflow_run:
    workflows: [oracle-release-linux, windows-oracle-package, oracle-release-macos]
    types: [completed]
permissions:
  contents: write
  actions: read
jobs:
  attach-and-publish:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/download-artifact@v4
        with:
          name: macos-arm64-${{ github.event.workflow_run.head_sha }}
          run-id: ${{ steps.runs.outputs.macos }}
          path: dist/macos-arm64
      - uses: actions/download-artifact@v4
        with:
          name: macos-x86_64-${{ github.event.workflow_run.head_sha }}
          run-id: ${{ steps.runs.outputs.macos }}
          path: dist/macos-x86_64
      - run: python3 scripts/release/oracle_release.py attach --tag "$TAG" --source-sha "$SOURCE_SHA" --dir dist/release
"""


def make_tree(linux=None, windows=None, macos=None, chain=None):
    """A scripted repo; an argument of False means the file is absent."""
    tmp = tempfile.mkdtemp(prefix="test-release-platforms.")
    wf = pathlib.Path(tmp) / guard.WORKFLOWS
    wf.mkdir(parents=True)
    if linux is not False:
        (wf / guard.LINUX).write_text(linux_wf() if linux is None else linux, encoding="utf-8")
    if windows is not False:
        (wf / guard.WINDOWS).write_text(windows_wf() if windows is None else windows, encoding="utf-8")
    if macos is not False:
        (wf / guard.MACOS).write_text(macos_wf() if macos is None else macos, encoding="utf-8")
    if chain is not False:
        (wf / guard.CHAIN).write_text(CHAIN_WF if chain is None else chain, encoding="utf-8")
    return pathlib.Path(tmp)


def run(argv):
    out, err = io.StringIO(), io.StringIO()
    saved = sys.argv
    sys.argv = [str(GUARD_PATH)] + argv
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = guard.main()
    finally:
        sys.argv = saved
    return rc, out.getvalue(), err.getvalue()


def static_case(title, expect_rc, needle, absent_ok=False, **kwargs):
    rc, out, err = run([str(make_tree(**kwargs))])
    text = out + err
    good = rc == expect_rc and (needle in text) and (absent_ok or "FAIL" not in out)
    if good:
        ok("%s -- код %d" % (title, expect_rc))
    else:
        bad("%s: ожидался код %d и текст %r, получен код %d; вывод: %s" % (title, expect_rc, needle, rc, text.strip()))


print("== статика ==")
static_case("полный набор: все три по тегу, все загрузки строгие", 0, "ok: the three packaging workflows", absent_ok=True)
static_case("Windows-воркфлоу ручной", 1, "does not start on a tag", windows=windows_wf("manual"))
static_case("macOS-воркфлоу ручной (только workflow_dispatch) -- красный", 1,
            "does not start on a tag", macos=macos_wf("manual"))
static_case("macOS-воркфлоу нет -- красный", 1, "oracle-release-macos.yml: no such workflow", macos=False)
static_case("if-no-files-found: warn в macOS-воркфлоу -- красный", 1,
            "oracle-release-macos.yml:21: upload-artifact without", macos=macos_wf(strict="warn"))
for arch, runner in (("arm64", "macos-15"), ("x86_64", "macos-15-intel")):
    row = "          - runner: %s\n            arch: %s" % (runner, arch)
    static_case("нет строки матрицы " + arch, 1, "matrix.include",
                macos=macos_wf().replace(row, "# " + row.replace("\n", "\n# ")))
    name = "macos-%s-${{ github.event.workflow_run.head_sha }}" % arch
    static_case("другой SHA у " + arch, 1, name,
                chain=CHAIN_WF.replace(name, "macos-%s-*" % arch))
    static_case("чужой run у " + arch, 1, name,
                chain=CHAIN_WF.replace(name + "\n          run-id: ${{ steps.runs.outputs.macos }}",
                                       name + "\n          run-id: 123"))
static_case("нет контрольной суммы", 1, "expected strict upload",
            macos=macos_wf().replace(".tar.gz.sha256", ".tar.gz"))
static_case("другой workflow", 1, "expected workflow name",
            macos=macos_wf().replace("name: oracle-release-macos", "name: oracle-macos"))
static_case("Intel скачан в каталог ARM", 1, "into dist/macos-x86_64",
            chain=CHAIN_WF.replace("dist/macos-x86_64", "dist/macos-arm64"))
static_case("дублирование строки Intel", 1, "matrix.include",
            macos=macos_wf().replace("arch: x86_64", "arch: x86_64\n          - runner: macos-15-intel\n            arch: x86_64"))
static_case("перепутаны архитектуры", 1, "matrix.include",
            macos=macos_wf().replace("arm64", "tmp").replace("x86_64", "arm64").replace("tmp", "x86_64"))
static_case("фиксированный runner", 1, "runs-on", macos=macos_wf().replace("${{ matrix.runner }}", "macos-15"))
static_case("общее имя артефакта", 1, "macos-${{ matrix.arch }}",
            macos=macos_wf().replace("name: macos-${{ matrix.arch }}-", "name: macos-"))
static_case("только контрольная сумма для Intel", 1, "tar.gz",
            macos=macos_wf().replace("macos-${{ matrix.arch }}.tar.gz\n", "macos-arm64.tar.gz\n"))
static_case("if-no-files-found снят в Linux-воркфлоу", 1, "oracle-release-linux.yml:12: upload-artifact without", linux=linux_wf("").replace("          if-no-files-found: \n", ""))
static_case("if-no-files-found: warn", 1, "without `if-no-files-found: error`", linux=linux_wf("warn"))
static_case("if-no-files-found: warn в Windows-воркфлоу", 1, "windows-oracle-package.yml:13: upload-artifact without", windows=windows_wf(strict="warn"))
static_case("разные теги у двух воркфлоу", 1, "fire on different tags", windows=windows_wf("wide"))
static_case("разные теги у Linux и macOS -- красный", 1, "fire on different tags", macos=macos_wf("wide"))
static_case("триггер только в комментарии не считается", 1, "does not start on a tag", windows=windows_wf("commented"))
static_case("строчная запись списка тегов читается", 0, "ok: the three packaging workflows", absent_ok=True, windows=windows_wf("block"))
static_case("`path: |` перед if-no-files-found не рвёт шаг", 0, "ok: the three packaging workflows", absent_ok=True)
static_case("Windows-воркфлоу нет", 1, "windows-oracle-package.yml: no such workflow", windows=False)
static_case("воркфлоу цепочки нет: ассеты прикрепляет рука", 1, "oracle-release.yml: no such workflow",
            chain=False)
static_case("цепочка слушает только Linux-воркфлоу", 1, "does not start on the completion of windows-oracle-package",
            chain=CHAIN_WF.replace("workflows: [oracle-release-linux, windows-oracle-package, oracle-release-macos]",
                                  "workflows: [oracle-release-linux]"))
static_case("цепочка не слушает macOS-воркфлоу -- красный", 1,
            "does not start on the completion of oracle-release-macos",
            chain=CHAIN_WF.replace("workflows: [oracle-release-linux, windows-oracle-package, oracle-release-macos]",
                                  "workflows: [oracle-release-linux, windows-oracle-package]"))
static_case("цепочка без contents: write", 1, "no `permissions: contents: write`",
            chain=CHAIN_WF.replace("contents: write", "contents: read"))
static_case("цепочка не собирает черновик", 1, "no `oracle_release.py attach` step",
            chain=CHAIN_WF.replace(
                'run: python3 scripts/release/oracle_release.py attach --tag "$TAG" --source-sha "$SOURCE_SHA" --dir dist/release',
                "run: gh release edit"))
static_case("цепочка не связывает исходник с упаковкой", 1, "does not bind the packaging source SHA",
            chain=CHAIN_WF.replace(' --source-sha "$SOURCE_SHA"', ""))
static_case("автоматическая публикация после тега запрещена", 1, "must leave a draft",
            chain=CHAIN_WF.replace(' --dir dist/release', ' --dir dist/release --publish'))
static_case("строчная запись списка воркфлоу читается", 0, "ok: the three packaging workflows", absent_ok=True,
            chain=CHAIN_WF.replace("workflows: [oracle-release-linux, windows-oracle-package, oracle-release-macos]",
                                  "workflows:\n      - oracle-release-linux\n      - 'windows-oracle-package'\n"
                                  "      - oracle-release-macos"))
# Шаблон, покрывающий только 0.1.x, в ОБОИХ воркфлоу: теги совпадают, но страж
# обязан видеть, что релиз 0.2.0 останется без упаковки.
static_case("шаблон тегов не покрывает все версии", 1, "do not cover oracle-v0.2.0",
            linux=linux_wf().replace("tags: ['oracle-v*']", "tags: ['oracle-v0.1.*']"),
            windows=windows_wf("narrow"))

print("== живой режим ==")

H = "a" * 64
V = "0.1.99"


def asset(name, digest=H, draft=False):
    a = {"name": name, "digest": "sha256:" + digest, "url": "https://api.example/assets/" + name}
    a["browser_download_url"] = "https://dl.example/" + name
    return a


def release(assets, sums=None, draft=False, tag="oracle-v" + V):
    if sums is None:
        sums = "".join("%s  %s\n" % (H, a["name"]) for a in assets if a["name"] != guard.SUMS)
    body = asset(guard.SUMS, draft=draft)
    body["_text"] = sums
    return {"tag_name": tag, "draft": draft, "assets": assets + [body]}


FULL = [asset("nova-oracle-%s-linux-x86_64.tar.gz" % V), asset("nova-oracle-%s-src.tar.gz" % V),
        asset("nova-oracle-%s-windows-x86_64.zip" % V), asset("nova-oracle-%s-macos-arm64.tar.gz" % V),
        asset("nova-oracle-%s-macos-x86_64.tar.gz" % V)]
NO_WIN = [a for a in FULL if "windows" not in a["name"]]
NO_ARM = [a for a in FULL if "macos-arm64" not in a["name"]]


class Reply:
    """What urlopen returns: a context manager whose read() gives the body."""

    def __init__(self, text):
        self.text = text

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False

    def read(self):
        return self.text.encode("utf-8")


class FakeNet:
    """Answers the guard's request from `self.release`; fails like the network."""

    def __init__(self):
        self.release = None
        self.failure = None

    def __call__(self, request, timeout=None):
        url = request.full_url
        if self.failure:
            raise self.failure
        if "/releases/tags/" in url:
            if self.release is None or self.release.get("draft"):
                raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
            return Reply(guard.json.dumps(self.release))
        if "/releases?" in url:
            guard.token()  # the guard must have asked for a token before this call
            # GitHub lists published releases together with drafts.
            return Reply(guard.json.dumps([self.release] if self.release else []))
        for a in self.release["assets"]:
            if self.release.get("draft") and url == a.get("browser_download_url"):
                raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
            if url in (a.get("url"), a.get("browser_download_url")):
                return Reply(a["_text"])
        raise AssertionError("неожиданный адрес: %s" % url)


net = FakeNet()
guard.urllib.request.urlopen = net
os.environ["GH_TOKEN"] = "selftest-token"


def live_case(title, argv, expect_rc, needle, **kwargs):
    net.release = kwargs.pop("release", None)
    net.failure = kwargs.pop("failure", None)
    saved_token = guard.token
    if kwargs.get("no_token"):
        guard.token = lambda: None
    try:
        rc, out, err = run(argv)
    finally:
        guard.token = saved_token
    text = out + err
    # Слово FAIL есть и в строке «вердикта нет» ("neither a pass nor a FAIL"),
    # поэтому судится не оно, а ЗНАК ВЕРДИКТА: "FAIL --" печатает только код 1.
    sign = {0: "ok:" in out and "FAIL --" not in text,
            1: "FAIL --" in err,
            2: "no verdict" in text and "FAIL --" not in text}[expect_rc]
    if rc == expect_rc and needle in text and sign:
        ok("%s -- код %d" % (title, expect_rc))
    else:
        bad("%s: ожидался код %d и текст %r, получен код %d; вывод: %s" % (title, expect_rc, needle, rc, text.strip()))


TAG = ["--tag", "oracle-v" + V]
live_case("полный релиз", TAG, 0, "ok: the release of oracle-v%s" % V, release=release(FULL))
live_case("в релизе нет Windows-ассета", TAG, 1, "has no nova-oracle-%s-windows-x86_64.zip" % V, release=release(NO_WIN))
live_case("в релизе нет macOS ARM64 -- красный", TAG, 1, "has no nova-oracle-%s-macos-arm64.tar.gz" % V,
          release=release(NO_ARM))
live_case("SHA256SUMS неполон (ассета src нет в списке)", TAG, 1, "is an asset but is not in SHA256SUMS",
          release=release(FULL, sums="%s  nova-oracle-%s-linux-x86_64.tar.gz\n%s  nova-oracle-%s-windows-x86_64.zip\n" % (H, V, H, V)))
live_case("SHA256SUMS называет несуществующий ассет", TAG, 1, "names nova-oracle-%s-darwin-aarch64.tar.gz, which is not an asset" % V,
          release=release(FULL, sums="%s  nova-oracle-%s-darwin-aarch64.tar.gz\n" % (H, V)))
live_case("хеш в SHA256SUMS расходится с digest ассета", TAG, 1, "GitHub's digest of the asset",
          release=release(FULL, sums="%s  nova-oracle-%s-linux-x86_64.tar.gz\n" % ("b" * 64, V)))
live_case("строка SHA256SUMS не формата `sha256  имя`", TAG, 1, "not a `sha256  name` line",
          release=release(FULL, sums="nova-oracle-%s-linux-x86_64.tar.gz\n" % V))
live_case("черновик полный (--draft)", TAG + ["--draft"], 0, "ok: the draft of oracle-v%s" % V,
          release=release([asset(n, draft=True) for n in (a["name"] for a in FULL)], draft=True))
live_case("черновик без Windows (--draft)", TAG + ["--draft"], 1, "the draft has no nova-oracle-%s-windows-x86_64.zip" % V,
          release=release([asset(n, draft=True) for n in (a["name"] for a in NO_WIN)], draft=True))
live_case("черновик без macOS ARM64 (--draft) -- красный", TAG + ["--draft"], 1,
          "the draft has no nova-oracle-%s-macos-arm64.tar.gz" % V,
          release=release([asset(n, draft=True) for n in (a["name"] for a in NO_ARM)], draft=True))
for draft in (False, True):
    intel = "nova-oracle-%s-macos-x86_64.tar.gz" % V
    without_intel = [a for a in FULL if a["name"] != intel]
    args = TAG + (["--draft"] if draft else [])
    state = "draft" if draft else "release"
    live_case(state + " без Intel", args, 1, "the %s has no %s" % (state, intel),
              release=release(without_intel, draft=draft))
    live_case(state + " без суммы Intel", args, 1, intel + " is an asset but is not in SHA256SUMS",
              release=release(FULL, sums="".join("%s  %s\n" % (H, a["name"]) for a in without_intel), draft=draft))
live_case("нет сети", TAG, 2, "no verdict", release=release(FULL),
          failure=urllib.error.URLError("name or service not known"))
live_case("релиза с таким тегом нет (404)", TAG, 2, "no verdict", release=None)
live_case("черновик без токена", TAG + ["--draft"], 2, "visible only with a token",
          release=release(FULL, draft=True), no_token=True)
live_case("черновика с таким тегом нет (с токеном)", TAG + ["--draft"], 2, "no draft release with tag", release=None)
live_case("тег не того вида", ["--tag", "v" + V], 2, "is not an oracle-vX.Y.Z tag")
# Опубликованный релиз есть, черновика нет: --draft НЕ судит опубликованный.
live_case("--draft при опубликованном релизе (черновика нет)", TAG + ["--draft"], 2,
          "no draft release with tag", release=release(FULL))

if FAILED == 0:
    print("селфтест check-release-platforms: " + str(CASES) + "/" + str(CASES) + " ok")
    sys.exit(0)
print("селфтест check-release-platforms: ЕСТЬ ПРОВАЛЫ" % (), file=sys.stderr)
sys.exit(1)
