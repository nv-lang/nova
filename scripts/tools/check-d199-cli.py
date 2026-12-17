"""Run under nova-heavy-slot --targeted from the repository root.

The fixture runner has its own lowering pipeline. Exercise the public CLI
and inspect its emitted calls, since runtime output alone cannot prove D199.
"""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")


def verify(nova, source, tmp):
    env = dict(os.environ, TMPDIR=str(tmp), NOVA_MULTI_TU="1", NOVA_MULTI_TU_JOBS="2")
    lines = source.read_text().splitlines()
    exe = tmp / "probe"
    errors = []
    for args in (["check", "--jobs", "2"],
                 ["build", "--toolchain", "clang", "--keep-artifacts", "-o", exe]):
        result = subprocess.run([nova, *args, source], env=env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        if source.parent.name == "neg":
            line, code = next((i + 2, s.split()[2]) for i, s in enumerate(lines)
                              if s.startswith("// nova:expect "))
            expected = rf"{re.escape(source.name)}:{line}:\d+: error: \[{code}\]"
            if result.returncode != 1 or not re.search(expected, result.stdout):
                errors.append(f"{args[0]} expected {code} at {line}, got {result.returncode}\n{result.stdout}")
        elif result.returncode:
            raise ValueError(result.stdout)
    if errors:
        raise ValueError("\n".join(errors))
    if source.parent.name == "neg":
        return
    expected = [s.removeprefix("// EXPECT_STDOUT ") for s in lines if s.startswith("// EXPECT_STDOUT ")]
    run = subprocess.run([exe], capture_output=True, text=True, timeout=5)
    if run.returncode or run.stdout.splitlines() != expected:
        raise ValueError(f"expected {expected}, got {run}")
    files = list(tmp.rglob("module-*.c"))
    if not files:
        raise ValueError("no per-module C output")
    c = "\n".join(line for path in files for line in path.read_text().splitlines()
                  if "SRC" not in line)
    if source.stem.endswith("_spec"):
        targets = re.findall(r"(\w*scale__cst_\d+)\(n\)", c)
        if len(targets) != 3 or targets[0] != targets[1] or targets[1] == targets[2]:
            raise ValueError(f"expected A A B specializations, got {targets}")
    elif source.stem.endswith("_plain"):
        if "scale_thunk" not in c:
            raise ValueError("missing free function thunk")
    elif re.search(r"\b\w*scale\(", c):
        raise ValueError("fully const function still emitted")
    elif source.stem.endswith("_value") and "scale__trampoline" not in c:
        raise ValueError("missing runtime trampoline")


failed = []
for name in sys.argv[2:] or ["div", "depth", "full", "mixed", "fold", "alias", "value", "plain", "spec"]:
    source, = Path("spec_tests/conformance").glob(f"*/d199_cli_{name}.nv")
    with tempfile.TemporaryDirectory() as work:
        try:
            verify(sys.argv[1], source, Path(work))
            print(name, "PASS", flush=True)
        except ValueError as error:
            print(name, error, flush=True)
            failed.append(name)
if failed:
    sys.exit(f"failed: {failed}")
