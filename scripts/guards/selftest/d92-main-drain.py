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


def check(nova, work, name, stdout, stderr, cg):
    binary = work / name
    env = dict(os.environ, NOVA_CACHE="0", NOVA_CG_INCLUDE=str(cg),
               NOVA_RT_DIR=str(cg / "nova_rt"))
    sp.run([nova, "build", "--toolchain", "clang", FIXTURES / (name + ".nv"),
            "-o", binary], env=env, check=True, timeout=300)
    result = sp.run([binary], cwd=work, capture_output=True, timeout=5)
    if (result.returncode, result.stdout, result.stderr) != (0, stdout, stderr):
        raise RuntimeError(result)
    print(name, "passed", flush=True)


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
    header.write_text(source.replace(anchor, anchor + """
    nova_scope_cancel_request(_nova_active_scope, NULL, NOVA_CANCEL_CAUSE_TOKEN);"""))
    check(nova, work, "d92_main_yield", b"before\n", b"", cg)
    check(nova, work, "d92_detach_throw", b"main done\n",
          b"nova: detach orphan fiber error (LogAndDrop): detached failure\n",
          ROOT / "compiler-codegen")


if __name__ == "__main__":
    if not sys.platform.startswith("linux") or len(sys.argv) != 3:
        sys.exit("Linux: python3 d92-main-drain.py <nova> <session-scratchpad>")
    with tempfile.TemporaryDirectory(dir=sys.argv[2]) as work:
        run(Path(sys.argv[1]).resolve(), Path(work).resolve())
