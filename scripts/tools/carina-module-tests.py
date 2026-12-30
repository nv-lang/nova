#!/usr/bin/env python3
"""Run the novac module tests with Carina b2 and Linux Clang.

The final PASS/FAIL/SKIP line counts module directories, including the
standalone control. The Blocks line counts executed and unrun test blocks.
Compilation failures fail the module, and their blocks are counted as unrun.
The work directory retains the inventory and diagnostics for each run.
"""
# SPDX-License-Identifier: MIT OR Apache-2.0
import argparse
from collections import defaultdict
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time


# Coverage for the 61998693d CI inventory. An intentional change to the
# suite must update this count together with its fixtures.
EXPECTED_BLOCKS = 605
CONTROL = Path("v9b_native/named_api_test.nv")
RUNTIME_UNITS = (
    "alloc_boehm", "effects", "fibers", "fiber_arena", "fiber_arena_win",
    "fiber_stats", "runtime", "driver", "typeid", "segv_diag", "net", "fs",
    "process", "eventloop",
)


class HarnessError(Exception):
    pass


class Progress:
    """Append diagnostic facts independently of the guard's captured stdout."""

    def __init__(self, path):
        self.path = path

    def record(self, **fields):
        if self.path is None:
            return
        try:
            with self.path.open("a", encoding="utf-8") as stream:
                stream.write(json.dumps(fields) + "\n")
        except OSError as exc:
            print(f"WARNING: module test progress unavailable: {exc}", flush=True)
            self.path = None

    @contextmanager
    def stage(self, stage, **details):
        self.record(event="started", stage=stage, **details)
        started = time.monotonic()
        result = {}
        try:
            yield result
        except Exception as exc:
            self.record(event="failed", stage=stage, elapsed_s=time.monotonic() - started,
                        error=type(exc).__name__, **details)
            raise
        else:
            self.record(event="finished", stage=stage, elapsed_s=time.monotonic() - started,
                        **details, **result)


def invoke(argv, env, cwd, output, timeout=600):
    error = output.with_suffix(output.suffix + ".stderr")
    with output.open("wb") as stdout, error.open("wb") as stderr:
        try:
            result = subprocess.run(argv, env=env, cwd=cwd, stdin=subprocess.DEVNULL,
                                    stdout=stdout, stderr=stderr, timeout=timeout)
        except subprocess.TimeoutExpired as exc:
            with error.open("ab") as log:
                log.write(f"\nTimed out after {timeout} seconds\n".encode())
            raise HarnessError(f"timeout: {output} and {error}") from exc
    if result.returncode:
        raise HarnessError(f"exit {result.returncode}: {output} and {error}")


def build(entry, root, scratch, name, args, env, logs):
    generated = scratch / "unit.c"
    unit_env = dict(env, NOVAC_SELF_PATH=str(root))
    try:
        with args.progress.stage("emit", module=name):
            invoke([args.b2, "emit", entry], unit_env, args.repo, generated)
    except HarnessError as exc:
        shutil.copyfile(generated, logs / f"{name}.emit.stdout")
        shutil.copyfile(generated.with_suffix(".c.stderr"), logs / f"{name}.emit.stderr")
        raise HarnessError(f"b2 emit failed: {logs / (name + '.emit.stdout')}") from exc
    with generated.open("rb") as stream:
        first_line = stream.readline()
    effect_count = re.fullmatch(rb"/\* nova-effect-count: ([0-9]+) \*/\r?\n", first_line)
    if not effect_count:
        raise HarnessError(f"{name}: b2 emitted no C effect-count header")
    exe = scratch / "unit"
    flags = [
        "-O0", "-D_GNU_SOURCE", "-DNOVA_USE_LIBUV=1", "-DNOVA_GC_BOEHM",
        "-DGC_THREADS", f"-DNOVA_MAX_EFFECT_STORAGES={effect_count[1].decode()}",
        "-I", args.runtime.parent, "-I", args.runtime / "libuv/include",
        "-Werror=implicit-function-declaration", "-ffunction-sections",
        "-fdata-sections", "-Wl,--gc-sections",
    ]
    # The source checkout has flat headers. The runtime also includes
    # gc/gc_mark.h, as it would from an installed Boehm library.
    headers = scratch / "include"
    headers.mkdir()
    (headers / "gc").symlink_to(args.runtime / "gc/include", target_is_directory=True)
    flags.extend(["-I", args.runtime / "gc/include", "-I", headers])
    units = [args.runtime / f"{unit}.c" for unit in RUNTIME_UNITS]
    with args.progress.stage("clang-link", module=name):
        invoke(["clang", *flags, generated, *units, args.libuv, args.gc,
                "-pthread", "-ldl", "-lrt", "-lm",
                "-o", exe], env, args.repo, logs / f"{name}.clang")
    return exe


def discover(source, files, args, env, logs):
    with tempfile.TemporaryDirectory(prefix="lexer-", dir=logs) as tmp:
        scratch = Path(tmp)
        root = scratch / "src"
        for module in ("builtins", "lex"):
            shutil.copytree(source / module, root / module)
        entry = root / "entry.nv"
        shutil.copyfile(Path(__file__).with_name("carina-test-spans.nv"), entry)
        lexer = build(entry, root, scratch, "lexer", args, env, logs)
        output = logs / "test-spans"
        with args.progress.stage("scan", module="lexer", files=len(files)):
            invoke([lexer, *files], env, args.repo, output)
    positions = {}
    for line in output.read_text().splitlines():
        if line.startswith("FILE "):
            index = int(line.removeprefix("FILE "))
            if index != len(positions) + 1 or index > len(files):
                raise HarnessError(f"unexpected file marker: {line}")
            spans = positions[files[index - 1]] = []
        else:
            if not positions:
                raise HarnessError("test span before file marker")
            start, end = map(int, line.split())
            spans.append((start, end))
    if list(positions) != files:
        raise HarnessError("the lexer did not account for every test file")
    return positions


def test_source(path, spans, first):
    original = path.read_bytes()
    chunks = []
    previous = 0
    cases = []
    for index, (start, body) in enumerate(spans, first):
        if (not previous <= start < body < len(original)
                or original[start:start + 4] != b"test" or original[body:body + 1] != b"{"):
            raise HarnessError(f"{path}: invalid test header span {start}:{body}")
        name = f"carina_ci_case_{index}"
        if name.encode() in original:
            raise HarnessError(f"{path}: generated name already exists: {name}")
        header = original[start:body]
        chunks.extend((original[previous:start],
                       f"export fn {name}() -> () ".encode(),
                       b"\n" * header.count(b"\n")))
        previous = body
        cases.append((name, original.count(b"\n", 0, start) + 1))
    chunks.append(original[previous:])
    return b"".join(chunks), cases


def entry_point(module, cases):
    branches = "".join(
        f'        if argv[1] == "{name}" {{\n'
        f'            {name}()\n'
        f'            println("CARINA-CI-PASS {name}")\n'
        '            return\n'
        '        }\n'
        for name, _, _ in cases
    )
    return (
        f"module novac.{module}\n"
        "import std.os.{args, real_os}\n\n"
        "fn main() {\n"
        "    with Os = real_os() {\n"
        "        ro argv = args()\n"
        "        assert(argv.len() == 2)\n"
        f"{branches}"
        '        panic("unknown CI test case")\n'
        "    }\n"
        "}\n"
    )


def run_module(directory, files, positions, source, args, env, logs):
    name = directory.name
    with tempfile.TemporaryDirectory(prefix=f"{name}-", dir=logs) as tmp:
        scratch = Path(tmp)
        root = scratch / "src"
        # The CLI's root main is outside the module being tested. Keep module
        # directories and their relative paths, including non-Nova assets.
        root.mkdir()
        for peer in sorted(source.iterdir()):
            if peer.is_dir():
                shutil.copytree(peer, root / peer.name)
            elif peer.name != "main.nv":
                shutil.copyfile(peer, root / peer.name)
        module = root / directory.relative_to(source)
        control = files == [source / CONTROL]
        cases = []
        if control:
            entry = module / "named_api_ci.nv"
            shutil.copyfile(files[0], entry)
            cases.append(("named_api", files[0], 1))
        else:
            for path in files:
                content, tests = test_source(path, positions[path], len(cases))
                staged = module / (path.stem.removesuffix("_test") + "_ci.nv")
                if staged.exists():
                    raise HarnessError(f"staging name already exists: {staged}")
                staged.write_bytes(content)
                cases.extend((test, path, line) for test, line in tests)
            entry = module / "carina_ci_main.nv"
            if entry.exists():
                raise HarnessError(f"entry name already exists: {entry}")
            entry.write_text(entry_point(name, cases))
        inventory = logs / f"{name}.cases"
        inventory.write_text("".join(
            f"{test}\t{path.relative_to(args.repo)}:{line}\n" for test, path, line in cases
        ))
        exe = build(entry, root, scratch, name, args, env, logs)
        passed = failed = 0
        for test, path, line in cases:
            output = scratch / "case.stdout"
            expected = b"named api ok" if control else f"CARINA-CI-PASS {test}".encode()
            try:
                with args.progress.stage("case", module=name, case=test,
                                         file=path.relative_to(args.repo).as_posix(), line=line):
                    invoke([exe] if control else [exe, test], env, args.repo, output)
                    lines = output.read_bytes().splitlines()
                    observed = lines if control else [
                        line for line in lines if line.startswith(b"CARINA-CI-PASS ")
                    ]
                    if observed != [expected]:
                        raise HarnessError("missing or unexpected completion output")
                    passed += 1
            except HarnessError as exc:
                failed += 1
                prefix = logs / f"{name}-{test}"
                shutil.copyfile(output, prefix.with_suffix(".stdout"))
                shutil.copyfile(output.with_suffix(".stdout.stderr"), prefix.with_suffix(".stderr"))
                print(f"  FAIL {path.relative_to(args.repo)}:{line}: {exc}; logs: {prefix}.*",
                      flush=True)
        return passed, failed


def make_env(args, logs):
    scratch = logs / "tmp"
    scratch.mkdir(exist_ok=True)
    return {
        "PATH": os.environ.get("PATH", os.defpath),
        "HOME": str(scratch),
        "TMPDIR": str(scratch),
        "NOVA_STD_PATH": str(args.std),
    }


def require_count(positions, expected):
    count = sum(map(len, positions.values()))
    if count != expected:
        raise HarnessError(f"expected {expected} test blocks, found {count}")
    return count


def execute(args, logs):
    env = make_env(args, logs)
    source = args.repo / "novac/src"
    with args.progress.stage("inventory") as inventory:
        files = sorted(source.rglob("*_test.nv"))
        positions = discover(source, files, args, env, logs)
        count = require_count(positions, EXPECTED_BLOCKS)
        control = source / CONTROL
        if control not in positions or positions[control]:
            raise HarnessError(f"missing standalone control or unexpected blocks: {CONTROL}")
        groups = defaultdict(list)
        for path in files:
            if path != control and not positions[path]:
                raise HarnessError(f"test file has no discovered blocks: {path}")
            groups[path.parent].append(path)
        if groups[control.parent] != [control]:
            raise HarnessError(f"control must be the only test entry in {control.parent}")
        inventory.update(modules=len(groups), files=len(files), blocks=count)

    outcomes = defaultdict(int)
    passed_blocks = failed_blocks = unrun_blocks = 0
    control_result = "FAIL"
    print(f"Inventory: {len(groups)} modules, {len(files)} files, {count} test blocks; logs: {logs}",
          flush=True)
    for directory, peers in groups.items():
        name = directory.name
        blocks = sum(len(positions[path]) for path in peers)
        print(f"Running {name} ({blocks} blocks)", flush=True)
        try:
            with args.progress.stage("module", module=name, blocks=blocks) as result:
                passed, failed = run_module(directory, peers, positions, source, args, env, logs)
                verdict = "PASS" if failed == 0 else "FAIL"
                if peers == [control]:
                    control_result = verdict
                else:
                    passed_blocks += passed
                    failed_blocks += failed
                print(f"{verdict} {name}: passed={passed} failed={failed}", flush=True)
                result.update(verdict=verdict, passed=passed, failed=failed)
        except HarnessError as exc:
            unrun_blocks += blocks
            verdict = "FAIL"
            print(f"FAIL {name}: {exc}; unrun blocks={blocks}", flush=True)
        outcomes[verdict] += 1

    print(f"Blocks: PASS {passed_blocks}  FAIL {failed_blocks}  UNRUN {unrun_blocks}"
          f"  CONTROL {control_result}")
    print(f"PASS: {outcomes['PASS']}  FAIL: {outcomes['FAIL']}  SKIP: 0")
    complete = passed_blocks + failed_blocks + unrun_blocks == count
    rc = 0 if complete and control_result == "PASS" and passed_blocks == count else 1
    args.progress.record(event="summary", exit_code=rc, modules_passed=outcomes["PASS"],
                         modules_failed=outcomes["FAIL"], blocks_passed=passed_blocks,
                         blocks_failed=failed_blocks, blocks_unrun=unrun_blocks,
                         control=control_result)
    return rc


def self_test(args, logs):
    env = make_env(args, logs)
    original = args.repo / "novac/src"
    with tempfile.TemporaryDirectory(prefix="selftest-", dir=logs) as tmp:
        repo = Path(tmp)
        source = repo / "novac/src"
        module = source / "source"
        shutil.copytree(original / "source", module)
        path = module / "source_test.nv"
        clean = path.read_bytes()
        local = argparse.Namespace(**vars(args))
        local.repo = repo

        removal = logs / "removed-block"
        removal.mkdir()
        header = b'test "slice is a view: pointer distance recovers the byte offset"'
        if clean.count(header) != 1:
            raise HarnessError("selftest deletion carrier changed")
        path.write_bytes(clean.replace(header, b"fn omitted_ci_test() -> ()"))
        positions = discover(original, [path], local, env, removal)
        try:
            require_count(positions, 2)
        except HarnessError as exc:
            if len(positions[path]) != 1:
                raise
            print(f"RED deleted block: {exc}")
        else:
            raise HarnessError("selftest deletion escaped the inventory check")

        for label, body, expected in (
            ("false-assert", clean.replace(b'assert(s == "main")', b'assert(s == "broken")'), (1, 1)),
            ("restored", clean, (2, 0)),
        ):
            run_logs = logs / label
            run_logs.mkdir()
            path.write_bytes(body)
            positions = discover(original, [path], local, env, run_logs)
            require_count(positions, 2)
            result = run_module(module, [path], positions, source, local, env, run_logs)
            if result != expected:
                raise HarnessError(f"selftest {label}: expected {expected}, got {result}")
        stderr = logs / "false-assert/source-carina_ci_case_0.stderr"
        if b'assert failed: s == "broken"' not in stderr.read_bytes():
            raise HarnessError("selftest did not fail at the mutated assertion")
        print(f"Selftest PASS: deletion rejected, false assertion rejected and restored; logs: {logs}")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("repo", "b2", "std", "runtime", "libuv", "work-dir"):
        help_text = "bootstrap libuv/libuv.a, with gc/libgc.a in the same bootstrap directory" if key == "libuv" else None
        parser.add_argument(f"--{key}", type=lambda path: Path(path).resolve(),
                            required=True, help=help_text)
    parser.add_argument("--progress-dir", type=Path, help="directory for diagnostic-only JSONL progress")
    parser.add_argument("--self-test", action="store_true", help="run scratch deletion and assertion mutations")
    args = parser.parse_args()
    args.work_dir.mkdir(parents=True, exist_ok=True)
    logs = Path(tempfile.mkdtemp(prefix="module-tests-", dir=args.work_dir))
    args.progress = Progress(None)
    if args.progress_dir is not None:
        try:
            args.progress_dir.mkdir(parents=True, exist_ok=True)
            partial = Path(tempfile.mkdtemp(prefix="module-tests.", dir=args.progress_dir))
            args.progress = Progress(partial / "progress.jsonl")
        except OSError as exc:
            print(f"WARNING: module test progress unavailable: {exc}", flush=True)
    try:
        args.gc = args.libuv.parent.parent / "gc/libgc.a"
        for path in (args.b2, args.libuv, args.gc, args.runtime / "gc/include/gc_mark.h"):
            if not path.is_file():
                raise HarnessError(f"missing bootstrap input: {path}")
        return (self_test if args.self_test else execute)(args, logs)
    except (HarnessError, OSError, ValueError) as exc:
        print(f"FAIL harness: {exc}; logs: {logs}")
        print("PASS: 0  FAIL: 1  SKIP: 0")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
