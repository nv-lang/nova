#!/usr/bin/env python3
"""Check D468 panic bytes before a lossy decoder can hide a split character."""
from pathlib import Path
import re
import shutil
import subprocess
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")


def check(nova, work, case, variant=None):
    source = Path(__file__).resolve().parents[2] / "spec_tests"
    project = work / (variant or case)
    project.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source / "nova.toml", project / "nova.toml")
    folder = Path("conformance/standalone") / case
    shutil.copytree(source / folder, project / folder, dirs_exist_ok=True)
    main = folder / (case + ".nv")
    markers = re.findall(r"^// EXPECT_STDERR (.+)$",
                         (project / main).read_text(encoding="utf8"), re.M)
    if variant == "shift":
        # A one-byte shift exercises both parities of the remaining room.
        callee = project / folder / "callee/callee.nv"
        data = callee.read_bytes()
        if data.count(b'"x') != 1:
            raise SystemExit("Unexpected interpolation fixture")
        callee.write_bytes(data.replace(b'"x', b'"xx'))
    if variant == "long_name":
        for path in (project / folder).rglob("*.nv"):
            text = re.sub(r"\binterp\b", "interp" + "x" * 700,
                          path.read_text(encoding="utf8"))
            path.write_bytes(text.encode())
        markers = ["[in interp", "... at callee.nv:5]", case + ".nv:20:"]
    exe = project / ("probe.exe" if sys.platform == "win32" else "probe")
    subprocess.run([nova, "build", "--toolchain", "clang", main, "-o", exe],
                   check=True, cwd=project, timeout=180)
    result = subprocess.run([exe], cwd=project, capture_output=True, timeout=15)
    stderr = result.stderr.decode("utf8")
    if result.returncode != 101 or not markers or any(m not in stderr for m in markers):
        raise SystemExit(f"{case}: exit {result.returncode}, stderr {stderr!r}")
    if case == "d468_one_place_no_param" and "[in " in stderr:
        raise SystemExit("Unexpected caller location")
    print("PASS", project.name, len(result.stderr))


if __name__ == "__main__":
    binary, scratch = map(Path, sys.argv[1:])
    for fixture in ("d468_long_requires_interp_utf8", "d468_long_assert_msg",
                    "d468_long_requires_msg", "d468_one_place_no_param"):
        check(binary.resolve(), scratch.resolve(), fixture)
    for variant in ("shift", "long_name"):
        check(binary.resolve(), scratch.resolve(), "d468_long_requires_interp_utf8", variant)
