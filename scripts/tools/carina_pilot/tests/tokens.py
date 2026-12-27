#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run with python3 -B tests/tokens.py NEW_SCRATCH_DIRECTORY NOVA_BINARY."""
import os
from pathlib import Path
import shutil
import subprocess
import sys

tests = Path(__file__).resolve().parent
repo = tests.parents[3]
root = Path(sys.argv[1]).resolve()
root.mkdir()
package = root / "token_monitor"
shutil.copytree(tests.parent / "token_monitor", package, ignore=shutil.ignore_patterns("target", "tokens"))
shutil.copyfile(tests / "token-monitor.nv", package / "src/main.nv")
(package / "compiler-codegen").symlink_to(repo / "compiler-codegen", target_is_directory=True)

env = os.environ.copy()
env.setdefault("NOVA_STD_PATH", str(repo / "std"))
env.setdefault("NOVA_MAXPROCS", "2")
compiler = shutil.which(sys.argv[2])
assert compiler, sys.argv[2]
subprocess.run([str(Path(compiler).resolve()), "build", "src/main.nv", "-o", "token-fixture"],
               cwd=package, env=env, check=True)
display = subprocess.check_output([package / "token-fixture", root], env=env, text=True)
assert [line.split()[-1] for line in display.splitlines() if "Итого" in line] == ["32", "43", "32", "32"]
print("PASS deduplication, partial records, scoped workers, cache, rolling and Moscow calendar windows")
