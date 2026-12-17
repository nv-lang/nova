# SPDX-License-Identifier: MIT OR Apache-2.0
"""Exercise main cancellation independently of OS signal policy on Linux."""
from pathlib import Path
import os
import shutil
import subprocess as sp
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[3]
FIXTURES = ROOT / "spec_tests/conformance/standalone"


def build(nova, work, name, cg):
    binary = work / name
    env = dict(os.environ, NOVA_CACHE="0", NOVA_CG_INCLUDE=str(cg),
               NOVA_RT_DIR=str(cg / "nova_rt"))
    sp.run([nova, "build", "--toolchain", "clang", FIXTURES / (name + ".nv"),
            "-o", binary], env=env, check=True, timeout=300)
    return binary


def check(binary, workers, stdout, stderr, case="local"):
    env = dict(os.environ, NOVA_MAXPROCS=str(workers), D92_REPORT=case)
    result = sp.run([binary], cwd=binary.parent, env=env, capture_output=True, timeout=5)
    if (result.returncode, result.stdout, result.stderr) != (0, stdout, stderr):
        raise RuntimeError((workers, case, result, stderr))
    print(binary.name, workers, case, "passed", flush=True)


def run(nova, work):
    # Request cancellation at the main fiber's checkpoint in a private runtime.
    # The actual throw, scope join and both drains remain production code.
    cg = work / "compiler-codegen"
    rt = cg / "nova_rt"
    shutil.copytree(ROOT / "compiler-codegen/nova_rt", rt,
                    ignore=shutil.ignore_patterns(".git", "build", "target"))
    header = rt / "fibers.h"
    source = header.read_text()
    anchor = "static inline void nova_fiber_yield(void) {"
    if source.count(anchor) != 1:
        raise RuntimeError("stale yield anchor")
    source = source.replace(anchor, anchor + """
    nova_scope_cancel_request(_nova_active_scope, NULL, NOVA_CANCEL_CAUSE_TOKEN);""")

    # The normal main fiber is pinned. Seed additional reports after its join
    # to exercise the worker path and both directions of D414 precedence.
    anchor = "    nova_runtime_main_epilogue_note();"
    if source.count(anchor) != 1:
        raise RuntimeError("stale drain anchor")
    header.write_text(source.replace(anchor, anchor + """
    const char* probe = getenv("D92_REPORT");
    if (probe && strcmp(probe, "local") != 0) {
        if (!q->first_error || q->first_error_kind != NOVA_THROW_CANCEL) abort();
        if (!strcmp(probe, "atomic")) q->first_error = NULL;
        if (!strcmp(probe, "user") || !strcmp(probe, "panic")) {
            q->first_error = "scope cancelled";
            q->first_error_kind = NOVA_THROW_USER;
        }
        NovaThrowKind remote = NOVA_THROW_CANCEL;
        if (!strcmp(probe, "typed")) remote = NOVA_THROW_USER_TYPED;
        if (!strcmp(probe, "panic")) remote = NOVA_THROW_PANIC;
        nova_fiber_report_atomic_kinded(q, "worker", remote, NULL, NULL, NOVA_TID_NONE);
    }"""))
    main = build(nova, work, "d92_main_yield", cg)
    for workers in (1, 4):
        for case, expected in [
            ("local", b""),
            ("atomic", b""),
            ("both", b""),
            ("user", b"nova: main scope error: scope cancelled\n"),
            ("typed", b"nova: main scope error: worker\n"),
            ("panic", b"nova: main scope error: worker\n"),
        ]:
            check(main, workers, b"before\n", expected, case)
    detach = build(nova, work, "d92_detach_throw", ROOT / "compiler-codegen")
    for workers in (1, 4):
        check(detach, workers, b"main done\n",
              b"nova: detach orphan fiber error (LogAndDrop): detached failure\n", "detach")


if __name__ == "__main__":
    if not sys.platform.startswith("linux") or len(sys.argv) != 3:
        sys.exit("Linux: python3 d92-main-drain.py <nova> <session-scratchpad>")
    with tempfile.TemporaryDirectory(dir=sys.argv[2]) as work:
        run(Path(sys.argv[1]).resolve(), Path(work).resolve())
