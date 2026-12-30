# SPDX-License-Identifier: MIT OR Apache-2.0
"""Verify that the package sweep stops before checking out a moved tag."""
from pathlib import Path
import runpy
import subprocess
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[3]
GATE = runpy.run_path(str(ROOT / "scripts/tools/checkout-gate-packages.py"))
LOCK = ROOT / "examples/nova.lock.toml"


class GatePackages(unittest.TestCase):
    def test_both_jobs_use_the_same_pins(self):
        workflow = (ROOT / ".github/workflows/nova-gate.yml").read_text(encoding="utf-8")
        self.assertEqual(workflow.count("run: python3 scripts/tools/checkout-gate-packages.py"), 2)
        self.assertEqual({row[0] for row in GATE["pins"](LOCK)}, {"http", "compress"})

    def test_missing_and_duplicate_packages(self):
        text = LOCK.read_text(encoding="utf-8")
        for replacement in ("absent", "http"):
            lock = Mock()
            lock.read_text.return_value = text.replace('name = "compress"', f'name = "{replacement}"')
            with self.assertRaises(ValueError):
                list(GATE["pins"](lock))

    def test_changed_tag_target(self):
        for name, url, tag, commit in GATE["pins"](LOCK):
            dest = Mock()
            dest.name = name
            other = ("0" if commit[0] != "0" else "1") + commit[1:]
            with patch.object(subprocess, "run") as run, patch.object(subprocess, "check_output") as rev:
                rev.return_value = other
                with self.assertRaisesRegex(ValueError, "lock requires"):
                    GATE["checkout"](dest, url, tag, commit)
                self.assertEqual(run.call_count, 2)
                self.assertEqual(run.call_args.args[0][-1], f"refs/tags/{tag}")
                rev.return_value = commit
                GATE["checkout"](dest, url, tag, commit)
                self.assertEqual(run.call_args.args[0][-3:], ["checkout", "--detach", commit])


if __name__ == "__main__":
    unittest.main()
