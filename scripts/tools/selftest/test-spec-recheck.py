"""Offline regression checks for the release audit."""
import runpy
import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch, mock_open

tool = runpy.run_path(str(Path(__file__).resolve().parents[1] / "spec-recheck.py"))


class RecheckTests(unittest.TestCase):
    def test_ranges(self):
        for text in ["findings 83–86 and 88", "находки 83–86 и 88"]:
            self.assertEqual(tool["findings"](text), [83, 84, 85, 86, 88])

    def test_drift(self):
        row = dict(decisions=["D99"], examples=["f.nv"], findings=[69], diagnostics={}, line=3)
        tool["compare_pair"]("test", [row], [row])
        for key, value in (("decisions", []), ("examples", []), ("findings", []), ("diagnostics", {"E_X": 1})):
            with self.assertRaisesRegex(ValueError, key):
                tool["compare_pair"]("test", [row], [dict(row, **{key: value})])

    def test_diff(self):
        old = dict(decisions={"D99": "before", "D1": "gone"}, chapters={},
                   cases={"f": dict(sha256="abc", status="pass")})
        new = dict(decisions={"D99": "after", "D2": "added"}, chapters={},
                   cases={"f": dict(sha256="abc", status="fail")})
        self.assertEqual(tool["changes"](old, new),
                         dict(added=["D2"], removed=["D1"], changed=["D99", "f"]))

    def test_zero_exit_alone_is_insufficient(self):
        for code, text, expected in [(0, "PASS: 1  FAIL: 0", "pass"),
                                     (0, "PASS: 0  FAIL: 0", "fail"),
                                     (0, "PASS: 1  FAIL: 1", "fail"),
                                     (1, "PASS: 1  FAIL: 0", "fail")]:
            cases = {"name.nv": {}}
            with patch.object(Path, "open", mock_open()), patch.object(Path, "read_text", return_value=text), \
                    patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], code)), \
                    patch("builtins.print"):
                tool["run_cases"](Path("nova"), cases, Path())
            self.assertEqual(cases["name.nv"]["status"], expected)


if __name__ == "__main__":
    unittest.main()
