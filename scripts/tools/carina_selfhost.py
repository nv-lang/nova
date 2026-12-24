#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Build a native Carina from the public 0.2.4 seed in a fresh directory."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tarfile
import zipfile

from carina_seed_sites import seed_sources
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "guards" / "lib"))
from novac_bin import novac_bin_name  # noqa: E402 -- #1607: the door naming Carina's binary

# Independent of the historical CI bootstrap pins. Verify before unpacking.
ARCHIVES = {
    "linux-x86_64": "51fa1843a4d4d6ba1fef007fe12192ebc6aa420e89e6545e2188f6c73d750b6f",
    "windows-x86_64": "655d3e089cbdd799439bdb4f24cadc52782e9c79ec03bfd2fbcdcc13037cee70",
}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def verify_seed(archive: Path, platform: str, dest: Path) -> Path:
    data = archive.read_bytes()
    if digest(data) != ARCHIVES.get(platform):
        raise ValueError(f"Expected the official Carina 0.2.4 {platform} archive")
    name = novac_bin_name(platform)
    member = f"nova-carina-0.2.4-{platform}/{name}"
    if name.endswith(".exe"):
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            binary = z.read(member)
    else:
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as t:
            binary = t.extractfile(member).read()
    dest.mkdir()
    exe = dest / name
    with exe.open("xb") as f:
        f.write(binary)
    exe.chmod(0o755)
    return exe


def build_linux(repo: Path, seed: Path, out: Path) -> Path:
    rt = repo / "compiler-codegen/nova_rt"
    env = dict(os.environ, NOVA_STD_PATH=str(repo / "std/src"),
               NOVAC_SELF_PATH=str(repo / "novac/src"), NOVA_MAXPROCS="2",
               NOVA_TARGET_OS="linux")
    env.pop("NOVAC_UNIT", None)
    env.pop("NOVA_CARINA_CAPTURE_DIR", None)

    def run(*cmd, **kwargs):
        print("Running", cmd[0], flush=True)
        return subprocess.run(cmd, check=True, env=env, cwd=out, timeout=1800, **kwargs)

    legacy = seed_sources(repo, out)

    def emit(compiler, stage):
        src = legacy if compiler == seed else Path("novac/src")
        c = out / (stage + ".c")
        with c.open("xb") as output:
            subprocess.run([compiler, "emit", src / "main.nv"], check=True, cwd=repo,
                           env=dict(env, NOVAC_SELF_PATH=src.as_posix()), stdout=output, timeout=1800)
        print(c.name, digest(c.read_bytes()), flush=True)
        return c

    def link(c, exe):
        with c.open("rb") as f:
            match = re.fullmatch(rb"/\* nova-effect-count: ([0-9]+) \*/", f.readline().strip())
        if not match or int(match[1]) < 1:
            raise ValueError(f"Invalid effect count in {c}")
        units = ("alloc_boehm effects fibers fiber_arena fiber_arena_win fiber_stats "
                 "runtime driver typeid segv_diag net fs process eventloop").split()
        # The 0.2.4 shell contains legacy pipe calls and an integer-encoded
        # pointer in an unused probe. Keep the diagnostics visible on Clang 16+.
        flags = ["-O0", "-ffunction-sections", "-fdata-sections",
            "-D_GNU_SOURCE", "-DNOVA_USE_LIBUV=1", "-DNOVA_GC_BOEHM", "-DGC_THREADS",
            f"-DNOVA_MAX_EFFECT_STORAGES={int(match[1])}", "-I", rt.parent,
            "-I", rt / "libuv/include", "-I", rt / "gc/include"]
        obj = c.with_suffix(".o")
        run("clang", *flags, "-Wno-error=implicit-function-declaration",
            "-Wno-error=int-conversion", "-c", c, "-o", obj)
        run("clang", *flags, "-Wl,--gc-sections", obj,
            *(rt / (name + ".c") for name in units), out / "uv/libuv.a", out / "gc/libgc.a",
            "-pthread", "-ldl", "-lrt", "-lm", "-o", exe)

    first = emit(seed, "stage1")
    for lib, build, target, flags in (
        ("gc", "gc", "gc", ["-DBUILD_SHARED_LIBS=OFF", "-Denable_threads=ON"]),
        ("libuv", "uv", "uv_a", ["-DLIBUV_BUILD_SHARED=OFF", "-DLIBUV_BUILD_TESTS=OFF"]),
    ):
        run("cmake", "-S", rt / lib, "-B", build, "-DCMAKE_BUILD_TYPE=Release", *flags)
        run("cmake", "--build", build, "--target", target, "-j2")
    exe = out / "novac"
    link(first, exe)
    second = emit(exe, "stage2")
    if first.read_bytes() != second.read_bytes():
        exe = out / "novac-stage3"
        link(second, exe)
        third = emit(exe, "stage3")
        if second.read_bytes() != third.read_bytes():
            raise ValueError("Carina failed to reach a C fixed point")
    smoke = out / "hello.nv"
    smoke.write_text('fn main() Io -> () { print("carina-smoke-ok") }\n', encoding="utf-8")
    with (out / "hello.c").open("xb") as output:
        run(exe, "emit", smoke, stdout=output)
    link(out / "hello.c", out / "hello")
    result = run(out / "hello", capture_output=True)
    if result.stdout != b"carina-smoke-ok" or result.stderr:
        raise ValueError(f"Native smoke failed: {result.stdout!r} {result.stderr!r}")
    return exe


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--seed", type=Path, required=True, help="0.2.4 distribution archive")
    parser.add_argument("--out", type=Path, required=True, help="new directory")
    args = parser.parse_args()
    host = platform.system().lower() + "-x86_64"
    if platform.machine().lower() not in ("amd64", "x86_64") or host not in ARCHIVES:
        parser.error("Requires Linux or Windows on x86-64")
    repo, out = args.repo.resolve(), args.out.absolute()
    for path in ("novac/src/main.nv", "std/nova.toml", "compiler-codegen/nova_rt/gc/extra/gc.c",
                 "compiler-codegen/nova_rt/libuv/include/uv.h"):
        if not (repo / path).is_file():
            parser.error(f"Missing {path}. Use the full source archive or initialize submodules")
    out.mkdir(parents=True)
    seed = verify_seed(args.seed, host, out / "seed")
    work = out / "build"
    work.mkdir()
    if host.startswith("windows"):
        from carina_windows_steps import build_windows
        exe = build_windows(repo, seed, work)
    else:
        exe = build_linux(repo, seed, work)
    report = {"platform": host, "archive_sha256": ARCHIVES[host],
              "seed_sha256": digest(seed.read_bytes()), "compiler": str(exe),
              "compiler_sha256": digest(exe.read_bytes()),
              "c_sha256": {p.name: digest(p.read_bytes()) for p in sorted(work.glob("*.c"))}}
    (out / "receipt.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print("Fixed point verified", exe)


if __name__ == "__main__":
    main()
