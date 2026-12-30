#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Targeted regressions for the Linux bootstrap receipt and diagnostic log."""

import io
import json
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import patch


DRIVER = Path(__file__).resolve().parents[2] / "tools/carina-linux-bootstrap.py"
VERIFY = runpy.run_path(str(DRIVER))["verify"]
BOOTSTRAP = VERIFY.__globals__


class BootstrapDiagnosticsTests(unittest.TestCase):
    def test_seed_conversion_stays_visible_and_does_not_propagate(self):
        flags = BOOTSTRAP["diagnostic_flags"]
        required = ["-Werror=implicit-function-declaration"]
        self.assertEqual(flags(True), required + ["-Wno-error=int-conversion"])
        self.assertEqual(flags(False), required)


class BootstrapReceiptTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="carina-bootstrap-test-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.out = self.root / "out"
        tools = self.root / "tools"
        tools.mkdir()
        self.clang = tools / "clang"
        for name in ("clang", "cmake", "make", "ld", "ar"):
            tool = tools / name
            tool.write_text(f"#!/bin/sh\nprintf '%s\\n' '{name} fixture 1'\n", encoding="utf-8")
            tool.chmod(0o755)
        self.enterContext(patch.object(BOOTSTRAP["os"], "defpath", str(tools)))
        self.source = {"revision": "a" * 40, "tree": "b" * 40}
        self.enterContext(patch.dict(BOOTSTRAP, source_identity=lambda repo, revision: self.source))

        for name in BOOTSTRAP["ARTIFACTS"]:
            path = self.out / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"fixture bytes\n")
        for name in ("b1", "b2", "smoke"):
            (self.out / name).chmod(0o755)
        env = BOOTSTRAP["bootstrap_env"](self.root, self.out)
        receipt = {
            "schema": 1,
            "profile": BOOTSTRAP["PROFILE"],
            "source": self.source,
            "seed": BOOTSTRAP["seed_identity"](),
            "driver": BOOTSTRAP["driver_identity"](),
            "tools": BOOTSTRAP["tool_identity"](env),
            "artifacts": BOOTSTRAP["artifact_hashes"](self.out),
        }
        (self.out / "receipt.json").write_text(json.dumps(receipt), encoding="utf-8")
        self.assertEqual(self.verify(), self.out / "b2")

    def verify(self):
        return VERIFY(self.root, self.source["revision"], self.out)

    def test_tool_bytes_change_with_same_version(self):
        with self.clang.open("a", encoding="utf-8") as tool:
            tool.write("# changed bytes, unchanged version output\n")
        with self.assertRaisesRegex(ValueError, "current build tools"):
            self.verify()

    def test_recorded_tools_are_changed(self):
        path = self.out / "receipt.json"
        original = path.read_text(encoding="utf-8")
        for change in ("version", "missing entry"):
            with self.subTest(change=change):
                receipt = json.loads(original)
                if change == "version":
                    receipt["tools"]["clang"]["version"] = "altered receipt"
                else:
                    del receipt["tools"]["clang"]
                path.write_text(json.dumps(receipt), encoding="utf-8")
                with self.assertRaisesRegex(ValueError, "current build tools"):
                    self.verify()

    def test_required_tool_is_missing(self):
        self.clang.unlink()
        with self.assertRaisesRegex(ValueError, "required tool is missing: clang"):
            self.verify()

    def test_b2_is_missing(self):
        (self.out / "b2").unlink()
        with self.assertRaisesRegex(ValueError, "missing executable.*b2"):
            self.verify()

    def test_b2_is_replaced(self):
        (self.out / "b2").write_bytes(b"replacement executable\n")
        with self.assertRaisesRegex(ValueError, "artifact SHA256 mismatch"):
            self.verify()

    def test_c3_differs(self):
        (self.out / "C3.c").write_bytes(b"changed C3\n")
        with self.assertRaisesRegex(ValueError, "C2.c and C3.c differ"):
            self.verify()

    def test_emit_stderr_is_logged_without_mixing_with_c(self):
        log = io.StringIO()
        source = self.root / "emit.c"
        BOOTSTRAP["run_logged"](
            "emit C3.c",
            [sys.executable, "-c", "import sys; print('/* C */'); print('warning: emit fixture', file=sys.stderr)"],
            env=BOOTSTRAP["bootstrap_env"](self.root, self.out),
            cwd=self.root, log=log, diagnostics=log, stdout_file=source,
        )
        self.assertEqual(source.read_bytes(), b"/* C */\n")
        self.assertIn("[emit C3.c]\nwarning: emit fixture\n", log.getvalue())


if __name__ == "__main__":
    unittest.main()
