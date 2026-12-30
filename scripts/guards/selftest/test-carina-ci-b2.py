#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Exercise the actual F1 and advisory step with synthetic bootstrap inputs."""

from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import textwrap
import unittest


ROOT = Path(__file__).resolve().parents[3]
WORKFLOW = (ROOT / ".github/workflows/carina-oracle-compat.yml").read_text()
ADVISORY = WORKFLOW.split("      - name: Oracle-backed guards (advisory)\n", 1)[1]
GATE = (ROOT / "scripts/gate-novac.sh").read_text()
F1 = GATE[GATE.index('step "novac-build (274.3/F1:'):GATE.index('step "novac-guards ')]
GUARDS = (
    "oracle-fresh", "differential", "module-tests", "lint", "build-clean",
    "cli-surface", "shell-freshness",
)
STUBS = """
git() { printf '%040d\\n' 0; }
python3() { printf '%s\\n' "$VERIFIER_OUTPUT"; }
step() { :; }
fail() { echo "$*" >&2; }
"""


class BootstrapConsumers(unittest.TestCase):
    def test_consumers(self):
        self.assertIn("        if: always()\n", ADVISORY)
        body = re.search(r"^        run: \|\n((?:^          .*\n)+)", ADVISORY, re.M)
        self.assertIsNotNone(body)
        for scenario in ("unset", "missing", "wrong-path", "valid"):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                tools = root / "scripts/tools"
                guards = root / "scripts/guards"
                tools.mkdir(parents=True)
                guards.mkdir()
                shutil.copyfile(ROOT / "scripts/tools/carina-verify-b2.sh",
                                tools / "carina-verify-b2.sh")
                out = root / "bootstrap"
                out.mkdir()
                (out / "build.log").write_text("fixture\n")
                b2 = out / "b2"
                other = out / "other"
                for binary in (other,) if scenario == "missing" else (b2, other):
                    binary.touch(mode=0o755)
                for name in GUARDS:
                    (guards / f"check-novac-{name}.sh").write_text(
                        'test "$NOVAC" = "$CARINA_BOOTSTRAP_DIR/b2" && '
                        'test "$CARINA_BUILD_LOG" = "$CARINA_BOOTSTRAP_DIR/build.log" || exit 99\n'
                        'echo invoked >> "$GUARD_LOG"\n'
                        + ("exit 1\n" if name == "lint" else "")
                    )
                env = {
                    "PATH": os.defpath, "ROOT": str(root),
                    "GITHUB_STEP_SUMMARY": str(root / "summary"),
                    "GUARD_LOG": str(root / "guard-log"),
                    "NOVAC_SMOKE_EXE_CACHE": str(root / "cache"),
                    "VERIFIER_OUTPUT": str(other if scenario == "wrong-path" else b2),
                }
                if scenario != "unset":
                    env["CARINA_BOOTSTRAP_DIR"] = str(out)
                valid = scenario == "valid"
                gate = subprocess.run(
                    ["bash", "-uc", STUBS + F1 + 'echo "reached compiler checks"'],
                    cwd=root, env=env, text=True, capture_output=True,
                )
                self.assertEqual(gate.returncode, 0 if valid else 1, gate.stderr)
                if valid:
                    self.assertIn("reached compiler checks", gate.stdout)
                else:
                    self.assertIn("Carina b2 verification failed", gate.stderr)
                    self.assertNotIn("reached compiler checks", gate.stdout)

                advisory = subprocess.run(
                    ["bash", "-c", STUBS + textwrap.dedent(body[1])],
                    cwd=root, env=env, text=True, capture_output=True,
                )
                self.assertEqual(advisory.returncode, 0, advisory.stderr)
                expected = ["| guard | verdict |", "|---|---|"]
                for name in GUARDS:
                    verdict = "SKIP (verified Carina b2 unavailable)"
                    if valid:
                        verdict = "RED (advisory)" if name == "lint" else "ok"
                    expected.append(f"| check-novac-{name}.sh | {verdict} |")
                self.assertEqual((root / "summary").read_text().splitlines(), expected)
                if valid:
                    self.assertEqual((root / "guard-log").read_text().splitlines(),
                                     ["invoked"] * len(GUARDS))
                else:
                    self.assertFalse((root / "guard-log").exists())


if __name__ == "__main__":
    unittest.main()
