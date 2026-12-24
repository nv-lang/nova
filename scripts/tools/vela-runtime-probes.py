#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run Linux C probes with the system libuv or the checkout's pinned submodule."""

import argparse
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
CG = ROOT / "compiler-codegen"
PROBES = ROOT / "spec_tests/conformance/standalone"
IDLE = "NOVA_WATCHDOG_DUMP_IDLE_SECS"
REASON = "reason=supervised-join-idle-1s"


def build(out, vendored):
    flags = ["-I", str(CG), "-D_GNU_SOURCE", "-O1", "-UNDEBUG", "-pthread",
             "-DNOVA_USE_LIBUV=1", "-DNOVA_GC_BOEHM", "-DGC_THREADS",
             "-fstack-clash-protection", "-ffunction-sections", "-fdata-sections"]
    uv_libs = ["-luv"]
    if vendored:
        source = CG / "nova_rt/libuv"
        target = out / "libuv-build"
        subprocess.run(["cmake", "-S", source, "-B", target, "-DBUILD_TESTING=OFF",
                        "-DLIBUV_BUILD_SHARED=OFF", "-DCMAKE_BUILD_TYPE=Release"], check=True)
        subprocess.run(["cmake", "--build", target, "--target", "uv_a", "--parallel", "2"],
                       check=True)
        flags.extend(["-I", str(source / "include")])
        uv_libs = [target / "libuv.a", "-ldl", "-lrt"]
    units = ("fibers", "fiber_arena", "segv_diag", "alloc_boehm", "effects",
             "runtime", "eventloop", "driver")
    sources = [CG / "nova_rt" / (name + ".c") for name in units]
    subprocess.run(["cc", *flags, "-c", *sources], cwd=out, check=True)
    objects = [out / (name + ".o") for name in units]
    for name in ("deadline_late_register", "vela_publish_once", "vela_idledump_ownership",
                 "vela_idledump_reset", "vela_idledump_yield_check"):
        subprocess.run(["cc", *flags, PROBES / (name + "_probe.c"), *objects,
                        "-Wl,--gc-sections", "-lgc", *uv_libs, "-lm", "-o", out / name],
                       cwd=out, check=True)


def run(out, name, *args, enabled=False, code=0, dump=False):
    env = os.environ.copy()
    env.pop(IDLE, None)
    if enabled:
        env[IDLE] = "1"
    label = f"{name} {' '.join(args)} idle={enabled}"
    proc = subprocess.run([out / name, *args], env=env, cwd=out, timeout=60,
                          text=True, capture_output=True)
    stderr_ok = proc.stderr.count(REASON) == 1 if dump else not proc.stderr
    if proc.returncode != code or not stderr_ok or "FAIL" in proc.stderr:
        raise SystemExit(f"{label} exit={proc.returncode}\n{proc.stdout}\n{proc.stderr}")
    print(label, proc.stdout.strip(), flush=True)
    return proc.stdout.splitlines()


def expect(actual, expected):
    if actual != expected:
        raise SystemExit(f"expected {expected!r}, got {actual!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vendored-libuv", action="store_true",
                        help="build and link the pinned libuv submodule with CMake")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="vela-probes-") as path:
        out = Path(path)
        build(out, args.vendored_libuv)
        expect(run(out, "vela_publish_once"), ["PASS: publish once probe checks=18 failures=0"])
        expect(run(out, "deadline_late_register"), [
            "PASS no-block stop=0 ready=0",
            "PASS armed-not-fired stop=0 ready=0",
            "PASS deadline-only stop=1 ready=0",
            "PASS token-only stop=1 ready=0",
            "PASS token-and-deadline stop=1 ready=0",
            "PASS post-pop stop=0 ready=0",
            "PASS ready-before-deadline-register stop=1 ready=1",
            "PASS nested outer deadline survives inner arm and both pops",
        ])
        expect(run(out, "vela_idledump_reset"), ["idle diagnostic header reset"])
        expect(run(out, "vela_idledump_ownership", code=2), [])
        for enabled in (False, True):
            counts = {"cross": 19, "native": 17, "nested": 20,
                      "migration": 23 if enabled else 21, "reuse": 21}
            for mode, count in counts.items():
                expect(run(out, "vela_idledump_ownership", mode, enabled=enabled),
                       [f"idle ownership {mode}: checks={count} failures=0"])
            expect(run(out, "vela_idledump_yield_check", enabled=enabled, dump=enabled),
                   ["idle join-yield check complete"])


if __name__ == "__main__":
    main()
