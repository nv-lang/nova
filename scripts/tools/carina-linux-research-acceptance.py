#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Bootstrap from the unpublished 69973e8ac candidate without using the official pin."""
import argparse
import filecmp
import hashlib
import io
import json
import platform
from pathlib import Path
import runpy
import shlex
import subprocess
import tarfile


ARCHIVE_SHA256 = "8f2650db393c9c18d528bd190edb644826df28e8bcf08b29f2bbddd4261ef350"
SEED_SHA256 = "08031df7d3dcd4079f37d8d1ec33d87794579a7990cc50d10a84d6ea2fbd492a"
SOURCE_REVISION = "69973e8acb3d35f48263d1ea4363cb50af1b3e95"
HELPERS = {
    "scripts/tools/carina-linux-bootstrap.py": "3edf621054c93cd5b14593c1a628bb6386983fc3ee88e56cdf2a48df8ceaaba9",
    "scripts/tools/carina-native-build.py": "276f4a085f3ce7ea3c204aaedc4087face213b65b2d7e21fb2a1f0f96cf42bb9",
    "scripts/guards/check-carina-p30.py": "d2cf3f7854006f07e2a38a197902e4bcbee100dfa6cd28f93ded9e0284677357",
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    repo, archive, out = (p.resolve() for p in (args.repo, args.archive, args.out))
    if (platform.system(), platform.machine()) != ("Linux", "x86_64"):
        raise SystemExit("Research seed acceptance requires Linux x86_64")
    archive_data = archive.read_bytes()
    if hashlib.sha256(archive_data).hexdigest() != ARCHIVE_SHA256:
        raise SystemExit("Candidate archive SHA256 mismatch")
    if out.is_relative_to(repo):
        raise SystemExit("Output directory must be outside the source checkout")
    for path, expected in HELPERS.items():
        if digest(repo / path) != expected:
            raise SystemExit(f"Source helper SHA256 mismatch: {path}")

    boot = runpy.run_path(str(repo / "scripts/tools/carina-linux-bootstrap.py"))
    native = boot["NATIVE"]
    guard = runpy.run_path(str(repo / "scripts/guards/check-carina-p30.py"))
    source = boot["source_identity"](repo, SOURCE_REVISION)
    runtime = repo / boot["RUNTIME"]
    out.mkdir()
    for name in ("home", "tmp", "unpacked"):
        (out / name).mkdir()
    env = boot["bootstrap_env"](repo, out)
    tools = boot["tool_identity"](env)
    prefix = "carina-research-69973e8ac"
    with tarfile.open(fileobj=io.BytesIO(archive_data), mode="r:gz") as packed:
        for name in ("novac", "SOURCE-SHA", "PROVENANCE.json", "SHA256SUMS"):
            member = packed.getmember(f"{prefix}/{name}")
            if not member.isfile():
                raise SystemExit(f"Unexpected member type: {name}")
            target = out / "unpacked" / name
            target.write_bytes(packed.extractfile(member).read())
            target.chmod(0o755 if name == "novac" else 0o644)
    unpacked = out / "unpacked"
    subprocess.run(["sha256sum", "-c", "SHA256SUMS"], cwd=unpacked, env=env, check=True)
    provenance = json.loads((unpacked / "PROVENANCE.json").read_text())
    seed = unpacked / "novac"
    if digest(seed) != SEED_SHA256 or provenance["candidate_sha256"] != SEED_SHA256:
        raise SystemExit("Candidate executable SHA256 mismatch")
    if (unpacked / "SOURCE-SHA").read_text().strip() != SOURCE_REVISION or provenance["source"] != source:
        raise SystemExit("Candidate source identity mismatch")

    def execute(label, argv, stdout=None, stderr=None):
        argv = [str(x) for x in argv]
        command = f"[{label}] {shlex.join(argv)}"
        print(command, flush=True)
        with (out / "commands.log").open("a") as log:
            print(command, file=log)
        result = subprocess.run(argv, cwd=repo, env=env, capture_output=True, timeout=900)
        (stdout or out / f"{label}.stdout").write_bytes(result.stdout)
        (stderr or out / f"{label}.stderr").write_bytes(result.stderr)
        with (out / "commands.log").open("a") as log:
            print(f"[{label}] exit={result.returncode}", file=log)
        if argv[0] == "clang" and result.stdout:
            raise SystemExit(f"{label} produced unexpected Clang stdout")
        if result.returncode:
            raise SystemExit(f"{label} exited {result.returncode}")
        return result

    for name, options, target in (
        ("libuv", ["-DLIBUV_BUILD_SHARED=OFF", "-DLIBUV_BUILD_TESTS=OFF"], "uv_a"),
        ("gc", ["-DBUILD_SHARED_LIBS=OFF", "-Denable_threads=ON"], "gc"),
    ):
        execute(f"configure-{name}", [
            "cmake", "-S", runtime / name, "-B", out / name, "-G", "Unix Makefiles",
            "-DCMAKE_C_COMPILER=clang", "-DCMAKE_BUILD_TYPE=Release",
            "-DBUILD_TESTING=OFF", *options,
        ])
        execute(f"build-{name}", ["cmake", "--build", out / name, "--target", target, "-j2"])

    def emit(compiler, entry, name):
        execute(f"emit-{name}", [compiler, "emit", entry], stdout=out / name)

    def compile_c(source, exe=None):
        count = native["effect_count_define"](source)
        if not count:
            raise SystemExit(f"Missing effect count: {source}")
        flags = [
            "-O0", "-D_GNU_SOURCE", "-DNOVA_USE_LIBUV=1", "-DNOVA_GC_BOEHM",
            "-DGC_THREADS", count, "-I", runtime.parent, "-I", runtime / "libuv/include",
            "-I", runtime / "gc/include", "-Werror=implicit-function-declaration",
        ]
        execute(f"syntax-{source.name}", ["clang", *flags, "-fsyntax-only", source],
                stderr=out / f"p30-{source.name}.log")
        if exe is not None:
            units = (*native["RT_SOURCES"], *native["RT_LIBUV_SOURCES"], "eventloop.c")
            execute(f"link-{exe.name}", [
                "clang", *flags, "-ffunction-sections", "-fdata-sections", "-Wl,--gc-sections",
                source, *(runtime / unit for unit in units), out / "libuv/libuv.a",
                out / "gc/libgc.a", "-pthread", "-ldl", "-lrt", "-lm", "-o", exe,
            ], stderr=out / f"p30-link-{exe.name}.log")

    entry = repo / "novac/src/main.nv"
    for number, compiler in enumerate((seed, out / "b1", out / "b2"), 1):
        name = f"C{number}.c"
        emit(compiler, entry, name)
        compile_c(out / name, out / f"b{number}")
    if guard["read_warnings"](out / "p30-link-b3.log", out / "C3.c"):
        raise SystemExit("Supplemental B3 link contains warnings")
    if not filecmp.cmp(out / "C1.c", out / "C2.c", shallow=False):
        raise SystemExit("Candidate did not start at the C fixed point")
    if not filecmp.cmp(out / "C2.c", out / "C3.c", shallow=False):
        raise SystemExit("C2 and C3 differ")
    smoke_source = out / "smoke.nv"
    smoke_source.write_text(native["SMOKE_SOURCE"])
    emit(out / "b2", smoke_source, "smoke.c")
    compile_c(out / "smoke.c", out / "smoke")
    smoke = execute("smoke", [out / "smoke"])
    if smoke.stdout != native["SMOKE_EXPECTED"].encode() or smoke.stderr:
        raise SystemExit("Unexpected smoke result")

    results = {}
    for name, source_name in guard["LOGS"].items():
        log = out / name
        warnings = guard["read_warnings"](log, out / source_name)
        results[name] = {"warnings": len(warnings), "sha256": digest(log)}
    (out / "stages.json").write_text(json.dumps(results, indent=2) + "\n")
    if any(entry["warnings"] for entry in results.values()):
        raise SystemExit("The research run contains warnings")
    if boot["source_identity"](repo, SOURCE_REVISION) != source:
        raise SystemExit("Source identity changed during acceptance")
    for path, expected in HELPERS.items():
        if digest(repo / path) != expected:
            raise SystemExit(f"Source helper changed during acceptance: {path}")
    if digest(seed) != SEED_SHA256:
        raise SystemExit("Candidate executable changed during acceptance")
    if boot["tool_identity"](env) != tools:
        raise SystemExit("Build tools changed during acceptance")
    artifacts = (
        "C1.c", "C2.c", "C3.c", "b1", "b2", "b3", "p30-link-b3.log",
        "smoke.c", "smoke", "smoke.stdout", "smoke.stderr", "commands.log",
        "libuv/libuv.a", "gc/libgc.a",
    )
    receipt = {
        "profile": "linux-x86_64-carina-69973e8ac-research-acceptance-v1",
        "source": source,
        "archive_sha256": ARCHIVE_SHA256,
        "driver_sha256": digest(Path(__file__)),
        "helpers": HELPERS,
        "seed_sha256": digest(seed),
        "tools": tools,
        "artifacts": {name: digest(out / name) for name in artifacts},
        "stages": results,
    }
    pending = out / "research-receipt.pending"
    pending.write_text(json.dumps(receipt, indent=2) + "\n")
    pending.replace(out / "research-receipt.json")
    print("C1=C2=C3, seven clean logs, smoke passed")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError, tarfile.TarError) as error:
        raise SystemExit(f"Research seed acceptance: {error}") from None
