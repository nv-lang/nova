# SPDX-License-Identifier: MIT OR Apache-2.0
"""Check #2421 and #2422 with nova build, including reachability pruning.

Run from the repository root with the CLI path and a session scratch directory.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check(cli, root, scratch):
    with tempfile.TemporaryDirectory(dir=scratch) as work:
        pkg = Path(work)
        (pkg / "src").mkdir()
        (pkg / "nova.toml").write_text(
            '[package]\nname = "probe"\nversion = "0.1.0"\n', encoding="utf8")
        source = pkg / "src/main.nv"
        for case, path in [
            ("timeout", "standalone/p2422_implicit_timeout.nv"),
            ("report", "neg/p2421_suppressed_order.nv"),
        ]:
            fixture = root / "spec_tests/conformance" / path
            text = fixture.read_text(encoding="utf8")
            module = "module " + fixture.parent.name + "." + fixture.stem
            if text.count(module) != 1:
                raise ValueError(module)
            source.write_text(text.replace(module, "module probe.main"), encoding="utf8")
            for split in ("0", "1"):
                exe = pkg / (case + split)
                subprocess.run([cli, "build", "--toolchain", "clang", source, "-o", exe],
                               env=dict(os.environ, NOVA_MULTI_TU=split, NOVA_CACHE="0"),
                               timeout=120, check=True)
                for mode in (("text", "json") if case == "report" else ("text",)):
                    run = subprocess.run([exe], capture_output=True, text=True, timeout=10,
                                         env=dict(os.environ, NOVA_PANIC_FORMAT=mode))
                    if case == "timeout":
                        ok = run.returncode == 0 and run.stdout == "7\n"
                    elif mode == "json":
                        data = json.loads(run.stderr)
                        ok = (run.returncode == 101 and data["message"] == "PRIMARY"
                              and data["suppressed"] == ["CLEANUP-FIRST", "CLEANUP-LAST"])
                    else:
                        ok = run.returncode == 101 and run.stderr.splitlines()[:3] == [
                            "nova: unhandled Fail: PRIMARY",
                            "  suppressed [1]: CLEANUP-FIRST",
                            "  suppressed [2]: CLEANUP-LAST",
                        ]
                    if not ok:
                        raise RuntimeError((case, split, mode, run))
                    print("PASS", case, split, mode, flush=True)


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), Path.cwd(), Path(sys.argv[2]).resolve())
