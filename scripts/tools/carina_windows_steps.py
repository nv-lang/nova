#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Windows steps of the Carina native (Oracle-free) candidate build.

build_windows(repo, seed, out) drives the existing
scripts/tools/carina-native-build.py through sys.executable:

    emit(seed -> stage1.c)   libs
    link(stage1.c -> stage1.exe)
    emit(stage1.exe -> stage2.c)
    stage1.c == stage2.c ?  verified = stage1.exe
                         :  link(stage2.c -> stage2.exe), emit(stage2.exe -> stage3.c),
                            require stage3.c == stage2.c, verified = stage2.exe
    smoke(verified) in a fresh directory

The returned path is always the executable whose output was proved stable,
and it is the only one that was smoke-tested. Any failed check raises
BuildError; nothing is returned on failure.

Standard library only, Python 3.10+. Nothing here runs nova, novac, a
compiler or the network directly: every child is the build tool.
"""
from __future__ import annotations

import hashlib
import os
import pathlib
import subprocess
import sys

# Interpreter that runs the tool. A module attribute so tests can substitute
# a fake runner without touching the real one.
PYTHON = sys.executable

BUILD_ENV = {
    "NOVA_MAXPROCS": "2",
    "NOVA_TARGET_OS": "windows",
}
# Never inherited by the tool or the compilers it runs.
BUILD_ENV_DROP = ("NOVAC_UNIT",)


class BuildError(RuntimeError):
    """A Windows build step failed its contract; no executable is returned."""


def build_windows(repo: pathlib.Path, seed: pathlib.Path, out: pathlib.Path) -> pathlib.Path:
    """Build and verify the Carina candidate on Windows; return the verified exe.

    repo: checkout with novac/, std/, compiler-codegen/nova_rt/ and the build
        tool, dependencies (libuv, bdwgc, libatomic_ops) initialized.
    seed: an already verified Carina executable for the target platform (the
          pin is the caller's business;
        this function does not re-verify or change it).
    out: a new directory (absent, or present and empty); all artefacts land
        there. Paths must be absolute.
    """
    repo, seed, out = _check_inputs(repo, seed, out)
    tool = repo / "scripts" / "tools" / "carina-native-build.py"
    if not tool.is_file():
        raise BuildError("build tool missing: %s" % tool)
    if not (repo / "novac" / "src" / "main.nv").is_file():
        raise BuildError("emit entry missing: %s" % (repo / "novac" / "src" / "main.nv"))

    env = child_env()
    # The caller may have created an empty `out` already.
    out.mkdir(parents=True, exist_ok=True)
    cache = out / "cache"

    from carina_seed_sites import seed_sources
    legacy = seed_sources(repo, out)
    stage1_c = out / "stage1.c"
    stage1_exe = out / "stage1.exe"
    stage2_c = out / "stage2.c"
    stage3_c = out / "stage3.c"

    def emit(compiler: pathlib.Path, target: pathlib.Path) -> None:
        src = legacy if compiler == seed else pathlib.Path("novac/src")
        _tool(tool, "emit", repo, env,
              "--repo", repo, "--seed", compiler, "--out", target,
              "--self-root", src, "--entry", src / "main.nv")
        if not target.is_file() or not target.read_bytes().lstrip().startswith(b"/*"):
            raise BuildError("emit produced no generated C: %s" % target)

    def link(c_file: pathlib.Path, exe_file: pathlib.Path) -> None:
        _tool(tool, "link", repo, env,
              "--repo", repo, "--cache", cache, "--c", c_file, "--out", exe_file)
        if not exe_file.is_file():
            raise BuildError("link reported success but %s is missing" % exe_file)

    emit(seed, stage1_c)
    _tool(tool, "libs", repo, env, "--repo", repo, "--cache", cache)
    link(stage1_c, stage1_exe)
    # The freshly linked compiler emits itself again.
    emit(stage1_exe, stage2_c)

    if _sha256(stage1_c) == _sha256(stage2_c):
        print("windows-steps: stage1.c == stage2.c, stage1.exe is self-reproducing", flush=True)
        verified = stage1_exe
    else:
        # The seed and the current sources disagree: the C of stage1.exe is
        # the candidate, provided it reproduces itself.
        print("windows-steps: stage1.c != stage2.c, building stage2", flush=True)
        stage2_exe = out / "stage2.exe"
        link(stage2_c, stage2_exe)
        emit(stage2_exe, stage3_c)
        if _sha256(stage2_c) != _sha256(stage3_c):
            raise BuildError(
                "stage3.c != stage2.c: the candidate compiler does not reproduce "
                "itself (%s sha256=%s, %s sha256=%s)"
                % (stage2_c, _sha256(stage2_c), stage3_c, _sha256(stage3_c))
            )
        verified = stage2_exe

    # The smoke subcommand deletes its workdir if it exists, so it gets a
    # dedicated fresh directory inside `out` and nothing else.
    smoke_dir = out / "smoke"
    if smoke_dir.exists():
        raise BuildError("smoke directory already exists: %s" % smoke_dir)
    _tool(tool, "smoke", repo, env,
          "--repo", repo, "--exe", verified, "--cache", cache, "--workdir", smoke_dir)
    if not verified.is_file():
        raise BuildError("verified executable missing after smoke: %s" % verified)
    print("windows-steps: verified %s sha256=%s" % (verified, _sha256(verified)), flush=True)
    return verified


def child_env() -> dict[str, str]:
    """Inherited environment plus the build variables, without NOVAC_UNIT."""
    env = dict(os.environ)
    for name in BUILD_ENV_DROP:
        env.pop(name, None)
    env.update(BUILD_ENV)
    return env


def _tool(tool: pathlib.Path, action: str, cwd: pathlib.Path, env: dict[str, str],
          *args: object) -> None:
    argv = [PYTHON, str(tool), action]
    argv += [str(arg) for arg in args]
    print("windows-steps: %s" % " ".join(argv), flush=True)
    try:
        proc = subprocess.run(argv, cwd=cwd, env=env, check=False, timeout=3600)
    except OSError as exc:
        raise BuildError("could not start the build tool: %s" % exc) from exc
    if proc.returncode != 0:
        raise BuildError("%s failed (exit %s)" % (action, proc.returncode))


def _check_inputs(repo: pathlib.Path, seed: pathlib.Path, out: pathlib.Path):
    repo, seed, out = pathlib.Path(repo), pathlib.Path(seed), pathlib.Path(out)
    for name, path in (("repo", repo), ("seed", seed), ("out", out)):
        if not path.is_absolute():
            raise BuildError("%s must be an absolute path, got %s" % (name, path))
    if not repo.is_dir():
        raise BuildError("repo missing: %s" % repo)
    if not seed.is_file():
        raise BuildError("seed executable missing: %s" % seed)
    if out.exists():
        if not out.is_dir():
            raise BuildError("out exists and is not a directory: %s" % out)
        if any(out.iterdir()):
            raise BuildError("out must be a new empty directory: %s" % out)
    return repo, seed, out


def _sha256(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()
