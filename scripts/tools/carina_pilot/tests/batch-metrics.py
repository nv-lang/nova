# SPDX-License-Identifier: MIT OR Apache-2.0
import contextlib
import io
import os
import runpy
import sys
import tempfile
from pathlib import Path

report = runpy.run_path(str(Path(__file__).resolve().parents[1] / "batch-metrics.py"))["report"]
with tempfile.TemporaryDirectory(dir=sys.argv[1]) as tmp:
    def sample(name, stamp, n):
        d = Path(tmp) / ("managed." + name)
        for sub in ("native", "verified", "current"):
            (d / sub).mkdir(parents=True)
        (d / "accepted").write_text("a" * 40)
        os.utime(d / "accepted", (stamp, stamp))
        (d / "verified/results.tsv").write_text("key\tcurrent_sha\tcurrent\n" + "".join(
            f"L{i:03}\t{'a'*64}\tC\n" for i in range(1, 119)))
        (d / "native/native.tsv").write_text("key\tsource_sha\toutcome\n" + "".join(
            f"L{i:03}\t{'a'*64}\tExitedZero\n" for i in range(1, 119)))
        (d / "native.decision").write_text("emitted\t118\nobjects\t118\nlinked\t118\npanics\t0\ndrivers\t0\n")
        (d / "packages.decision").write_text("correct\t0\nexecutions\t0\nrefusals\t0\nregressions\t0\n")
        (d / "current/inputs.sha256").write_text(("a"*64 + "  test\n") * 36)
        for i in range(1, 19):
            ds = ['{"code":"E_NOVAC_SUBSET"}'] * (n if i == 4 else 0)
            (d / f"current/P{i:02}.json").write_text('{"diags":[' + ",".join(ds) + ']}')
        return d

    def summary():
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            report(current)
        return out.getvalue()

    current = sample("now", 200000, 2)
    assert "нет принятой базы" in summary()
    old = sample("old", 113600, 4)
    previous = sample("prev", 190000, 1)
    sample("future", 210000, 7)
    s = summary()
    assert s.startswith("Сводка записана ") and s.splitlines()[0].endswith("+03:00")
    assert "Срез данных 1970-01-03T10:33:20+03:00" in s
    assert "P04 4 → 2 (-2, -50.0%)" in s and "P04 1 → 2 (+1, +100.0%)" in s
    assert "24 часа · 2" in s
    (old / "current/inputs.sha256").write_text(("b"*64 + "  test\n") * 36)
    assert "За 24 часа · входы несопоставимы" in summary()
    (previous / "current/P01.json").unlink()
    assert "За партию · неполная база" in summary()
print("PASS batch metrics")
