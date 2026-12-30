#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run the four D87/D88 probes with a verified Linux Carina bootstrap."""
import hashlib
import json
import os
from pathlib import Path
import runpy
import shlex
import subprocess
import sys


PROBES = (
    "contextual-option",
    "contextual-record",
    "default-never",
    "nested-handler",
    "typed-int",
)


def run(argv, label, work, env, repo, stdout=None):
    argv = [str(arg) for arg in argv]
    with (work / f"{label}.command").open("w") as command:
        print(shlex.join(argv), file=command)
    with (stdout or work / f"{label}.stdout").open("wb") as out, (
        work / f"{label}.stderr"
    ).open("wb") as err:
        result = subprocess.run(argv, cwd=repo, env=env, stdout=out, stderr=err)
    (work / f"{label}.exit").write_text(f"{result.returncode}\n")
    return result.returncode


def main():
    built, out = (Path(arg).resolve() for arg in sys.argv[1:])
    repo = Path.cwd()
    probes = Path(__file__).resolve().parent
    observed = {path.parent.name for path in probes.glob("*/p.nv") if path.is_file()}
    expected = set(PROBES)
    if observed != expected:
        missing = ", ".join(sorted(expected - observed)) or "-"
        extra = ", ".join(sorted(observed - expected)) or "-"
        raise SystemExit(f"Unexpected probe set: missing={missing}; extra={extra}")
    for name in PROBES:
        stdout = probes / name / "expected.stdout"
        if not stdout.is_file():
            raise SystemExit(f"Missing expected stdout: {name}")
    receipt = json.loads((built / "receipt.json").read_text())
    if receipt["source"]["revision"] != "69973e8acb3d35f48263d1ea4363cb50af1b3e95":
        raise SystemExit("Unexpected bootstrap source revision")
    for artifact in ("b2", "libuv/libuv.a", "gc/libgc.a"):
        with (built / artifact).open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if digest != receipt["artifacts"][artifact]:
            raise SystemExit(f"Bootstrap SHA256 mismatch: {artifact}")

    out.mkdir()
    for name in ("home", "tmp"):
        (out / name).mkdir()
    env = {
        "HOME": str(out / "home"), "TMPDIR": str(out / "tmp"),
        "PATH": os.defpath, "LC_ALL": "C", "TZ": "UTC", "NOVA_MAXPROCS": "2",
        "NOVA_TARGET_OS": "linux", "NOVAC_SELF_PATH": str(repo / "novac/src"),
        "NOVA_STD_PATH": str(repo / "std/src"),
    }
    native = runpy.run_path(str(repo / "scripts/tools/carina-native-build.py"))
    rt = repo / "compiler-codegen/nova_rt"
    units = (*native["RT_SOURCES"], *native["RT_LIBUV_SOURCES"], "eventloop.c")
    results = []
    for name in PROBES:
        source = probes / name / "p.nv"
        work = out / name
        work.mkdir()
        c_file, exe = work / "probe.c", work / "probe"
        if run([built / "b2", "emit", source], "emit", work, env, repo, c_file):
            results.append((name, "EMIT_FAIL"))
            continue
        count = native["effect_count_define"](c_file)
        if count is None:
            results.append((name, "MISSING_EFFECT_COUNT"))
            continue
        argv = [
            "clang", "-O0", "-D_GNU_SOURCE", "-DNOVA_USE_LIBUV=1", "-DNOVA_GC_BOEHM",
            "-DGC_THREADS", count, "-I", rt.parent, "-I", rt / "libuv/include",
            "-I", rt / "gc/include", "-Werror=implicit-function-declaration",
            "-ffunction-sections", "-fdata-sections", "-Wl,--gc-sections", c_file,
            *(rt / unit for unit in units), built / "libuv/libuv.a", built / "gc/libgc.a",
            "-pthread", "-ldl", "-lrt", "-lm", "-o", exe,
        ]
        if run(argv, "link", work, env, repo):
            results.append((name, "LINK_FAIL"))
            continue
        status = run([exe], "native", work, env, repo)
        matches = (work / "native.stdout").read_bytes() == source.with_name("expected.stdout").read_bytes()
        clean_stderr = (work / "native.stderr").stat().st_size == 0
        verdict = "PASS" if status == 0 and matches and clean_stderr else "OUTPUT_FAIL"
        results.append((name, verdict))
    print("probe\tverdict")
    for probe, verdict in results:
        print(f"{probe}\t{verdict}")
    return int(any(verdict != "PASS" for _, verdict in results))


if __name__ == "__main__":
    sys.exit(main())
