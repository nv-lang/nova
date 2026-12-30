#!/usr/bin/env python3
"""Exercise the standalone P30 checker with synthetic Clang captures."""

from datetime import date
import hashlib
import importlib.util
import json
import runpy
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[1] / "check-carina-p30.py"
SPEC = importlib.util.spec_from_file_location("check_carina_p30", SCRIPT)
P30 = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(P30)

TODAY = date(2026, 12, 30)
MESSAGE = "synthetic warning [-Wtest]"


class TestDriverContract(unittest.TestCase):
    def test_driver_captures(self):
        driver = runpy.run_path(str(SCRIPT.parents[1] / "tools/carina-linux-bootstrap.py"))
        self.assertEqual(driver["seed_identity"](), P30.SEED)
        captures = {name for name in driver["ARTIFACTS"] if name.startswith("p30-")}
        self.assertEqual(captures, set(P30.LOGS))


class TestP30(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.policy = self.root / "exceptions.json"
        seed = dict(P30.SEED, exe_sha256=self.artifact("seed", b"synthetic seed"))
        pin = patch.object(P30, "SEED", seed)
        pin.start()
        self.addCleanup(pin.stop)
        artifacts = {"seed": seed["exe_sha256"]}
        for name in set(P30.LOGS.values()):
            artifacts[name] = self.artifact(name, b"int a;\n")
        self.c1_hash = artifacts["C1.c"]
        self.receipt = {"schema": 1, "seed": dict(seed), "artifacts": artifacts}
        for name in P30.LOGS:
            artifacts[name] = self.artifact(name, b"")
        self.write_receipt()

    def artifact(self, name, data):
        (self.root / name).write_bytes(data)
        return hashlib.sha256(data).hexdigest()

    def write_receipt(self):
        (self.root / "receipt.json").write_text(json.dumps(self.receipt), encoding="utf-8")

    def warning(self, name, message=MESSAGE, count=1, column=5):
        row = f"{P30.LOGS[name]}:1:{column}: warning: {message}\n"
        (self.root / name).write_text(row * count + f"{count} warning{'s' if count > 1 else ''} generated.\n",
                                      encoding="utf-8")

        self.receipt["artifacts"][name] = P30.sha256(self.root / name)
        self.write_receipt()

    def test_truncated_capture(self):
        for name in P30.LOGS:
            with self.subTest(name=name):
                self.warning(name)
                (self.root / name).write_bytes(b"")
                self.assertIn(f"{name}: diagnostic log does not match the bootstrap receipt", self.check())

    def entry(self, **changes):
        return {
            "log": "p30-C1.c.log",
            "line": 1,
            "column": 5,
            "message": MESSAGE,
            "reason": "Synthetic inherited emission",
            "owner": "Carina team",
            "registry": "https://github.com/nv-lang/nova/blob/" + "a" * 40 + "/docs/plans/221.1-bug-sweep.md#L123",
            "expires": "2026-12-31",
            **changes,
        }

    def exceptions(self, *entries, c1_hash=None):
        self.policy.write_text(json.dumps({
            "c1_sha256": c1_hash or self.c1_hash,
            "entries": entries,
        }), encoding="utf-8")

    def check(self, approved=False):
        return P30.check(self.root, self.root, self.policy if approved else None, TODAY)

    def test_quiet_logs_and_exact_c1_matches(self):
        self.assertEqual(self.check(), [])
        link = "p30-link-b1.log"
        self.warning("p30-C1.c.log")
        self.warning(link)
        self.exceptions(self.entry())
        self.assertIn(f"{link}: 1 unapproved warnings", self.check(approved=True))
        self.exceptions(self.entry(), self.entry(log=link))
        self.assertEqual(self.check(approved=True), [])

    def test_same_category_at_other_location_is_new(self):
        self.warning("p30-C1.c.log", column=6)
        self.exceptions(self.entry())
        result = "\n".join(self.check(approved=True))
        self.assertIn("unapproved", result)
        self.assertIn("stale", result)

    def test_pattern_is_literal(self):
        self.warning("p30-C1.c.log")
        self.exceptions(self.entry(message=".* [-Wtest]"))
        result = "\n".join(self.check(approved=True))
        self.assertIn("unapproved", result)
        self.assertIn("stale", result)

    def test_approved_c1_window(self):
        self.warning("p30-C1.c.log")
        self.exceptions(self.entry(expires="2027-02-01"))
        self.assertEqual(P30.check(self.root, self.root, self.policy, date(2027, 1, 31)), [])
        with self.assertRaisesRegex(ValueError, "expired"):
            P30.check(self.root, self.root, self.policy, date(2027, 2, 1))
        for change in ({"expires": "2027-02-02"}, {"owner": "Other team"}):
            self.exceptions(self.entry(**change))
            with self.assertRaises(ValueError):
                self.check(approved=True)

    def test_expired_and_invalid_metadata(self):
        for changes in ({"expires": TODAY.isoformat()}, {"reason": ""}, {"owner": " "},
                        {"registry": "https://example.invalid/registry#123"}, {"line": True}):
            with self.subTest(changes=changes):
                self.exceptions(self.entry(**changes))
                with self.assertRaises(ValueError):
                    self.check(approved=True)

    def test_policy_for_other_c1_is_rejected(self):
        self.exceptions(self.entry(), c1_hash="0" * 64)
        with self.assertRaisesRegex(ValueError, "exact C1"):
            self.check(approved=True)

    def test_stale_exception(self):
        self.exceptions(self.entry())
        self.assertIn("stale exception", "\n".join(self.check(approved=True)))

    def test_duplicate_warning_and_exception(self):
        self.warning("p30-C1.c.log", count=2)
        self.assertIn("duplicate warning", "\n".join(self.check()))
        self.exceptions(self.entry(), self.entry())
        with self.assertRaisesRegex(ValueError, "duplicate exception"):
            self.check(approved=True)

    def test_other_stages_each_require_zero(self):
        for name, source in P30.LOGS.items():
            if source == "C1.c":
                continue
            with self.subTest(name=name):
                self.warning(name)
                self.assertIn(f"{name}: 1 unapproved warnings", self.check())
                self.exceptions(self.entry(log=name))
                with self.assertRaisesRegex(ValueError, "limited to C1"):
                    self.check(approved=True)
                (self.root / name).write_bytes(b"")

    def test_missing_truncated_and_unrecognized_logs(self):
        for name in P30.LOGS:
            with self.subTest(name=name):
                path = self.root / name
                path.unlink()
                self.assertIn(name, "\n".join(self.check()))
                path.write_bytes(b"")
        log = self.root / "p30-C1.c.log"
        log.write_text(f"C1.c:1:5: warning: {MESSAGE}\n", encoding="utf-8")
        self.assertIn("summary", "\n".join(self.check()))
        log.write_text("clang: error: invocation failed\n", encoding="utf-8")
        self.assertIn("unrecognized", "\n".join(self.check()))

    def test_wrong_seed_or_artifact(self):
        self.artifact("seed", b"different executable")
        with self.assertRaisesRegex(ValueError, "seed executable"):
            self.check()
        self.artifact("seed", b"synthetic seed")
        self.receipt["seed"]["revision"] = "0" * 40
        self.write_receipt()
        with self.assertRaisesRegex(ValueError, "pinned Carina"):
            self.check()
        self.receipt["seed"] = dict(P30.SEED)
        self.write_receipt()
        self.artifact("C1.c", b"int b;\n")
        with self.assertRaisesRegex(ValueError, "does not match the bootstrap receipt"):
            self.check()


if __name__ == "__main__":
    unittest.main()
