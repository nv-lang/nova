#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Build or verify the independent Linux x86-64 Carina b2 for CI.

Use a clean checkout with recursive submodules and a new output directory
outside the checkout. The build requires Clang, CMake and Make.
"""

from __future__ import annotations

import argparse
import filecmp
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import runpy
import shlex
import shutil
import subprocess
import sys
import tarfile

NATIVE = runpy.run_path(str(Path(__file__).with_name("carina-native-build.py")))
SEED_NAME = "carina-4eb1e1bcc-linux-x86_64-b2"
SEED_URL = f"https://github.com/nv-lang/nova/releases/download/carina-seed-v0.2.4.1/{SEED_NAME}.tar.gz"
SEED_ARCHIVE_SHA = "c615d5fd5932e5f7badbadb2f47916b920d5d4c2d0226bc56786960e1e6407c0"
SEED_EXE_SHA = "0f95d6eeacb548a1133fca7cf83b428bae16601e79e8b06328e9dc61bc6df0a8"
SEED_REVISION = "4eb1e1bcc40d76ddd2937cd7146360de795f4993"
PROFILE = "linux-x86_64-clang-O0-static-libuv-bdwgc-v1"
RUNTIME = "compiler-codegen/nova_rt"
SUBMODULES = ("libuv", "gc", "libatomic_ops")
SOURCE_PATHS = (
    "novac", "std", "compiler-codegen", "nova.toml",
    "novac/src/emit_c/shell.nv", "novac/src/emit_c/shell.tpl.c",
)
ARTIFACTS = (
    "seed", "b1", "b2", "C1.c", "C2.c", "C3.c", "build.log", "prototypes.log",
    "p30-C1.c.log", "p30-C2.c.log", "p30-C3.c.log", "p30-smoke.c.log",
    "p30-link-b1.log", "p30-link-b2.log", "p30-link-smoke.log",
    "smoke.c", "smoke", "smoke.stdout", "libuv/libuv.a", "gc/libgc.a",
)


def sha256(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def git(repo: Path, *args: str) -> str:
    return subprocess.check_output(
        ["git", "-C", str(repo), *args], text=True, timeout=60,
        env={"PATH": os.defpath, "LC_ALL": "C", "GIT_OPTIONAL_LOCKS": "0"},
    ).strip()


def source_identity(repo: Path, revision: str) -> dict:
    if re.fullmatch(r"[0-9a-f]{40}", revision) is None:
        raise ValueError("--revision must be a full lowercase Git SHA")
    if git(repo, "rev-parse", "--show-toplevel") != str(repo) or git(repo, "rev-parse", "HEAD") != revision:
        raise ValueError(f"source checkout does not match {revision}: {repo}")
    if git(repo, "status", "--porcelain", "--untracked-files=all", "--ignore-submodules=none"):
        raise ValueError("source checkout or submodules contain local changes")
    if git(repo, "status", "--porcelain", "--ignored=matching", "--", *SOURCE_PATHS):
        raise ValueError("build inputs contain ignored local files")
    modules = {}
    for name in SUBMODULES:
        path = repo / RUNTIME / name
        expected = git(repo, "rev-parse", f"{revision}:{RUNTIME}/{name}")
        if git(path, "rev-parse", "--show-toplevel") != str(path) or git(path, "rev-parse", "HEAD") != expected:
            raise ValueError(f"submodule {name} does not match gitlink {expected}")
        if git(path, "status", "--porcelain", "--untracked-files=all", "--ignored=matching"):
            raise ValueError(f"submodule {name} contains local files")
        modules[name] = expected
    return {
        "revision": revision,
        "tree": git(repo, "rev-parse", f"{revision}^{{tree}}"),
        "inputs": {name: git(repo, "rev-parse", f"{revision}:{name}") for name in SOURCE_PATHS},
        "submodules": modules,
    }


def extract_seed(archive: Path, out: Path) -> Path:
    data = archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != SEED_ARCHIVE_SHA:
        raise ValueError(f"seed archive SHA256 mismatch: expected {SEED_URL}")
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        member = tar.getmember("novac")
        if not member.isfile():
            raise ValueError("seed executable is not a regular archive member")
        binary = tar.extractfile(member).read()
    if hashlib.sha256(binary).hexdigest() != SEED_EXE_SHA:
        raise ValueError("seed executable SHA256 mismatch")
    seed = out / "seed"
    seed.write_bytes(binary)
    seed.chmod(0o755)
    return seed


def diagnostic_flags(legacy_seed: bool) -> list[str]:
    # C1 alone contains the old seed's unused integer-encoded argv_probe
    # pointer. Keep the warning visible in both Clang invocations.
    flags = ["-Werror=implicit-function-declaration"]
    if legacy_seed:
        flags.append("-Wno-error=int-conversion")
    return flags


def artifact_hashes(out: Path) -> dict:
    for name in ("b1", "b2", "smoke"):
        if not (out / name).is_file() or not os.access(out / name, os.X_OK):
            raise ValueError(f"missing executable: {out / name}")
    if not filecmp.cmp(out / "C2.c", out / "C3.c", shallow=False):
        raise ValueError("C fixed point failed: C2.c and C3.c differ")
    return {name: sha256(out / name) for name in ARTIFACTS}


def driver_identity() -> dict:
    driver = Path(__file__)
    return {
        driver.name: sha256(driver),
        "carina-native-build.py": sha256(driver.with_name("carina-native-build.py")),
    }


def seed_identity() -> dict:
    return {"url": SEED_URL, "revision": SEED_REVISION, "archive_sha256": SEED_ARCHIVE_SHA,
            "exe_sha256": SEED_EXE_SHA}


def bootstrap_env(repo: Path, out: Path) -> dict[str, str]:
    return {
        "HOME": str(out / "home"), "TMPDIR": str(out / "tmp"),
        "PATH": os.defpath, "LC_ALL": "C", "TZ": "UTC", "NOVA_MAXPROCS": "2",
        "NOVA_TARGET_OS": "linux", "NOVAC_SELF_PATH": str(repo / "novac/src"),
        "NOVA_STD_PATH": str(repo / "std/src"),
    }


def tool_identity(env: dict[str, str]) -> dict:
    tools = {}
    for name in ("clang", "cmake", "make", "ld", "ar"):
        found = shutil.which(name, path=env["PATH"])
        if found is None:
            raise ValueError(f"required tool is missing: {name}")
        path = Path(found).resolve(strict=True)
        version = subprocess.check_output(
            [found, "--version"], env=env, stderr=subprocess.STDOUT, timeout=60,
        ).decode("utf-8", "replace").splitlines()
        if not version or not version[0].strip():
            raise ValueError(f"required tool returned no version: {name}")
        tools[name] = {"path": str(path), "sha256": sha256(path), "version": version[0]}
    return tools


def run_logged(label, argv, *, env, cwd, log, diagnostics, stdout_file=None):
    argv = [str(arg) for arg in argv]
    print(f"[{label}] {shlex.join(argv)}", file=log, flush=True)
    result = NATIVE["run"](argv, env=env, cwd=cwd, timeout=900, what=label)
    print(f"[{label}]", file=diagnostics)
    if result.stderr:
        print(result.stderr.decode("utf-8", "replace").rstrip("\n"), file=diagnostics, flush=True)
    if stdout_file is not None:
        stdout_file.write_bytes(result.stdout)
    elif result.stdout:
        print(result.stdout.decode("utf-8", "replace").rstrip("\n"), file=diagnostics, flush=True)
    return result


def verify(repo: Path, revision: str, out: Path) -> Path:
    identity = source_identity(repo, revision)
    receipt = json.loads((out / "receipt.json").read_text(encoding="utf-8"))
    if receipt["schema"] != 1 or receipt["profile"] != PROFILE or receipt["source"] != identity:
        raise ValueError("bootstrap receipt does not match the source checkout or profile")
    if receipt["driver"] != driver_identity() or receipt["seed"] != seed_identity():
        raise ValueError("bootstrap receipt does not match the driver or seed")
    if receipt["tools"] != tool_identity(bootstrap_env(repo, out)):
        raise ValueError("bootstrap receipt does not match the current build tools")
    if receipt["artifacts"] != artifact_hashes(out):
        raise ValueError("bootstrap artifact SHA256 mismatch")
    return out / "b2"


def build(repo: Path, revision: str, archive: Path, out: Path) -> Path:
    out.mkdir()
    with (out / "build.log").open("w", encoding="utf-8") as log, \
         (out / "prototypes.log").open("w", encoding="utf-8") as prototypes:
        try:
            receipt = build_stages(repo, revision, archive, out, log, prototypes)
        except (OSError, ValueError, subprocess.SubprocessError) as exc:
            print(f"FAILED: {exc}", file=log)
            raise
    receipt["artifacts"] = artifact_hashes(out)
    pending = out / "receipt.pending"
    pending.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    pending.replace(out / "receipt.json")
    return out / "b2"


def build_stages(repo, revision, archive, out, log, prototypes):
    identity = source_identity(repo, revision)
    print(f"Source: {revision}\nProfile: {PROFILE}", file=log, flush=True)
    seed = extract_seed(archive, out)
    for name in ("home", "tmp"):
        (out / name).mkdir()
    env = bootstrap_env(repo, out)
    tools = tool_identity(env)
    for name, tool in tools.items():
        print(f"[tool {name}] {tool['path']} ({tool['version']})", file=log, flush=True)

    def run(label, argv, *, stdout_file=None, diagnostics=log, cwd=out):
        return run_logged(
            label, argv, env=env, cwd=cwd, log=log, diagnostics=diagnostics,
            stdout_file=stdout_file,
        )

    rt = repo / RUNTIME
    for name, options, target in (
        ("libuv", ["-DLIBUV_BUILD_SHARED=OFF", "-DLIBUV_BUILD_TESTS=OFF"], "uv_a"),
        ("gc", ["-DBUILD_SHARED_LIBS=OFF", "-Denable_threads=ON"], "gc"),
    ):
        build_dir = out / name
        configure = ["cmake"]
        if name == "gc":
            # The pinned GC declares 3.5. Use the 3.10 policy floor on CMake 4
            # and let older CMake ignore the environment variable.
            configure = ["cmake", "-E", "env", "CMAKE_POLICY_VERSION_MINIMUM=3.10", "cmake"]
        run(f"configure {name}", [
            *configure, "-S", rt / name, "-B", build_dir, "-G", "Unix Makefiles",
            "-DCMAKE_C_COMPILER=clang", "-DCMAKE_BUILD_TYPE=Release", "-DBUILD_TESTING=OFF", *options,
        ])
        run(f"build {name}", ["cmake", "--build", build_dir, "--target", target, "-j2"])

    def emit(compiler, entry, c_file):
        run(f"emit {c_file.name}", [compiler, "emit", entry], stdout_file=c_file, cwd=repo)

    def compile_c(source, exe=None, *, legacy_seed=False):
        effect_count = NATIVE["effect_count_define"](source)
        if effect_count is None:
            raise ValueError(f"no valid effect count in {source}")
        flags = [
            "-O0", "-D_GNU_SOURCE", "-DNOVA_USE_LIBUV=1", "-DNOVA_GC_BOEHM", "-DGC_THREADS",
            effect_count, "-I", rt.parent, "-I", rt / "libuv/include", "-I", rt / "gc/include",
        ]
        checks = diagnostic_flags(legacy_seed)
        audit = run(f"check prototypes {source.name}", [
            "clang", *flags, *checks,
            "-fsyntax-only", source,
        ], diagnostics=prototypes)
        (out / f"p30-{source.name}.log").write_bytes(audit.stderr)
        if exe is not None:
            units = (*NATIVE["RT_SOURCES"], *NATIVE["RT_LIBUV_SOURCES"], "eventloop.c")
            linked = run(f"link {exe.name}", [
                "clang", *flags, *checks, "-ffunction-sections", "-fdata-sections",
                "-Wl,--gc-sections", source, *(rt / unit for unit in units),
                out / "libuv/libuv.a", out / "gc/libgc.a", "-pthread", "-ldl", "-lrt", "-lm",
                "-o", exe,
            ])
            (out / f"p30-link-{exe.name}.log").write_bytes(linked.stderr)

    entry = repo / "novac/src/main.nv"
    c1, c2, c3 = (out / f"C{i}.c" for i in range(1, 4))
    b1, b2 = out / "b1", out / "b2"
    emit(seed, entry, c1)
    compile_c(c1, b1, legacy_seed=True)
    emit(b1, entry, c2)
    compile_c(c2, b2)
    emit(b2, entry, c3)
    compile_c(c3)
    if not filecmp.cmp(c2, c3, shallow=False):
        raise ValueError("C fixed point failed: C2.c and C3.c differ")
    smoke_source = out / "smoke.nv"
    smoke_source.write_text(NATIVE["SMOKE_SOURCE"], encoding="utf-8")
    emit(b2, smoke_source, out / "smoke.c")
    compile_c(out / "smoke.c", out / "smoke")
    result = run("smoke b2", [out / "smoke"], stdout_file=out / "smoke.stdout")
    if result.stdout != NATIVE["SMOKE_EXPECTED"].encode() or result.stderr:
        raise ValueError("native b2 smoke output differs")
    if source_identity(repo, revision) != identity:
        raise ValueError("source checkout changed during bootstrap")
    print("C2=C3 and b2 smoke passed", file=log)
    return {
        "schema": 1, "profile": PROFILE, "source": identity, "tools": tools,
        "seed": seed_identity(), "driver": driver_identity(),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    for action in ("build", "verify"):
        command = commands.add_parser(action)
        command.add_argument("--repo", type=Path, required=True)
        command.add_argument("--revision", required=True)
        command.add_argument("--out", type=Path, required=True)
        if action == "build":
            command.add_argument("--seed", type=Path, required=True, help=SEED_URL)
    args = parser.parse_args()
    try:
        if platform.system() != "Linux" or platform.machine() != "x86_64":
            raise ValueError("requires Linux x86-64")
        repo, out = args.repo.resolve(), args.out.resolve()
        if out.is_relative_to(repo):
            raise ValueError("--out must be outside the source checkout")
        if args.action == "build":
            result = build(repo, args.revision, args.seed.resolve(), out)
        else:
            result = verify(repo, args.revision, out)
        print(result)
        return 0
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError, tarfile.TarError) as exc:
        print(f"carina-linux-bootstrap: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
