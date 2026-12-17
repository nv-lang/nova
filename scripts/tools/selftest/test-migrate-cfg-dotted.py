#!/usr/bin/env python3
"""Selftest of scripts/tools/migrate-cfg-dotted.py (plan 42.18, phase 3.1).

Every cell holds a refusal and a success: a tool that always refuses, or
always rewrites, fails here the same way as a broken one.

    python3 scripts/tools/selftest/test-migrate-cfg-dotted.py
"""
from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOL = Path(__file__).resolve().parents[1] / "migrate-cfg-dotted.py"
sys.dont_write_bytecode = True
_spec = importlib.util.spec_from_file_location("migrate_cfg_dotted", TOOL)
m = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = m
assert _spec.loader is not None
_spec.loader.exec_module(m)


def run(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run([sys.executable, TOOL.as_posix(), *args], capture_output=True, text=True)


class TextTest(unittest.TestCase):
    def test_table_of_d99(self):
        cases = {
            '#cfg(target_os = "linux")': "#cfg(os.linux)",
            '#cfg(!target_os = "linux")': "#cfg(!os.linux)",
            '#cfg(target_os = "linux" || target_os = "macos")': "#cfg(os.linux || os.macos)",
            '#cfg(!target_os = "windows" && feature = "tls")': "#cfg(!os.windows && feature.tls)",
        }
        for src, want in cases.items():
            with self.subTest(src=src):
                self.assertEqual(m.migrate_text(src), (want, src.count(" = ")))

    def test_grouping_negation_and_precedence_are_kept(self):
        src = '#cfg((target_os = "linux" || target_os = "macos") && !feature = "legacy")\n'
        self.assertEqual(m.migrate_text(src)[0], "#cfg((os.linux || os.macos) && !feature.legacy)\n")

    def test_spacing_and_multiline_are_kept(self):
        src = '#cfg(  target_os="unix"\n      ||\n      feature   =   "a"  )\n'
        self.assertEqual(m.migrate_text(src)[0], "#cfg(  os.unix\n      ||\n      feature.a  )\n")

    def test_comment_inside_attribute_is_kept(self):
        src = '#cfg(target_os = "posix" /* host */ || feature = "x") // tail\n'
        self.assertEqual(m.migrate_text(src)[0], "#cfg(os.posix /* host */ || feature.x) // tail\n")

    def test_crlf_is_kept(self):
        src = 'module m\r\n#cfg(target_os = "windows")\r\nfn f() -> int => 1\r\n'
        out = m.migrate_text(src)[0]
        self.assertEqual(out, 'module m\r\n#cfg(os.windows)\r\nfn f() -> int => 1\r\n')
        self.assertNotIn("\n", out.replace("\r\n", ""))

    def test_strings_and_comments_outside_are_untouched(self):
        old = '#cfg(target_os = "linux")'
        src = (
            f'module m\nlet s = "{old}"\n'
            f"// {old}\n"
            f"/* {old} */\n"
            f'let t = "a \\" #cfg(target_os = \\"macos\\") b"\n'
            f'fn quote() -> str => "#cfg(feature = \\"tls\\")"\n'
        )
        self.assertEqual(m.migrate_text(src), (src, 0))

    def test_feature_names_outside_identifier_grammar_keep_quotes(self):
        src = '#cfg(feature = "http-2")\n#cfg(feature = "if")\n#cfg(feature = "a\\"b")\n'
        self.assertEqual(
            m.migrate_text(src)[0],
            '#cfg(feature."http-2")\n#cfg(feature."if")\n#cfg(feature."a\\"b")\n',
        )

    def test_mixed_inside_one_condition_is_fully_migrated(self):
        src = '#cfg(os.linux || target_os = "macos")'
        self.assertEqual(m.migrate_text(src), ("#cfg(os.linux || os.macos)", 1))

    def test_identifier_named_like_a_key_outside_attribute_is_untouched(self):
        src = 'let target_os = "linux"\nlet feature = "tls"\nfn cfg() -> int => 1\n'
        self.assertEqual(m.migrate_text(src), (src, 0))

    def test_idempotent(self):
        src = '#cfg(!target_os = "windows" && feature = "tls")\n'
        once = m.migrate_text(src)[0]
        self.assertEqual(m.migrate_text(once), (once, 0))

    def test_unknown_os_is_reported_with_position(self):
        with self.assertRaises(m.Unknown) as ctx:
            m.migrate_text('module m\n#cfg(target_os = "linxu")\n')
        self.assertEqual(m.location('module m\n#cfg(target_os = "linxu")\n', ctx.exception.offset), "2:18")
        self.assertIn("linxu", ctx.exception.message)

    def test_unknown_key_and_empty_feature_are_refused(self):
        for body in ('arch = "x86"', 'feature = ""', "target_os", 'target_os == "linux"', "feature = x"):
            with self.subTest(body=body), self.assertRaises(m.Unknown):
                m.migrate_text(f"#cfg({body})")

    def test_unbalanced_attribute_is_refused(self):
        with self.assertRaises(m.Unknown):
            m.migrate_text('#cfg(target_os = "linux"\nfn f() -> int => 1\n')


class CliTest(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="nova-migrate-cfg-")
        self.root = Path(self._tmp.name)

    def tearDown(self):
        self._tmp.cleanup()

    def write(self, name: str, text: str) -> Path:
        p = self.root / name
        p.write_bytes(text.encode("utf-8"))
        return p

    def test_preview_prints_a_diff_and_writes_nothing(self):
        p = self.write("a.nv", '#cfg(target_os = "linux")\n')
        r = run(p.as_posix())
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("-#cfg(target_os = \"linux\")", r.stdout)
        self.assertIn("+#cfg(os.linux)", r.stdout)
        self.assertEqual(p.read_text(), '#cfg(target_os = "linux")\n')

    def test_write_then_nothing_to_do(self):
        p = self.write("a.nv", 'module a\r\n#cfg(target_os = "linux")\r\n')
        self.assertEqual(run("--write", p.as_posix()).returncode, 0)
        self.assertEqual(p.read_bytes(), b"module a\r\n#cfg(os.linux)\r\n")
        r = run("--write", p.as_posix())
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("nothing to do", r.stdout)
        self.assertEqual(p.read_bytes(), b"module a\r\n#cfg(os.linux)\r\n")

    def test_unknown_case_stops_the_whole_run(self):
        good = self.write("good.nv", '#cfg(target_os = "linux")\n')
        bad = self.write("bad.nv", 'module bad\n#cfg(feature = "ok")\n#cfg(target_os = "linxu")\n')
        r = run("--write", good.as_posix(), bad.as_posix())
        self.assertEqual(r.returncode, 1)
        self.assertIn("bad.nv:3:", r.stderr)
        self.assertIn("nothing written", r.stderr)
        self.assertEqual(good.read_text(), '#cfg(target_os = "linux")\n')
        self.assertEqual(bad.read_text(), 'module bad\n#cfg(feature = "ok")\n#cfg(target_os = "linxu")\n')

    def test_check_finds_a_spliced_old_atom_and_passes_clean_text(self):
        old = self.write("old.nv", '#cfg(os.linux || target_os = "macos")\n')
        clean = self.write("clean.nv", '#cfg(os.linux || os.macos)\nlet s = "#cfg(target_os = \\"linux\\")"\n')
        self.assertEqual(run("--check", clean.as_posix()).returncode, 0)
        r = run("--check", old.as_posix())
        self.assertEqual(r.returncode, 2)
        self.assertIn("old.nv: 1 old #cfg atom(s)", r.stdout)

    def test_directory_needs_r(self):
        r = run(self.root.as_posix())
        self.assertEqual(r.returncode, 3)
        (self.root / "sub").mkdir()
        self.write("sub/a.nv", '#cfg(feature = "tls")\n')
        self.assertEqual(run("--write", "-r", self.root.as_posix()).returncode, 0)
        self.assertEqual((self.root / "sub" / "a.nv").read_text(), "#cfg(feature.tls)\n")

    def test_missing_file_is_a_usage_error(self):
        self.assertEqual(run(str(self.root / "nope.nv")).returncode, 3)


if __name__ == "__main__":
    unittest.main()
