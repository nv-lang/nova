# SPDX-License-Identifier: MIT OR Apache-2.0
"""Tests for ``verify_seed(archive, platform, dest) -> Path`` (carina_selfhost.py).

Contract: a genuine public archive is verified and only its executable is
unpacked under ``dest``; a one-byte mutation, a foreign platform, an occupied
``dest`` or a missing input raises ``ValueError``/``OSError`` and leaves foreign
files untouched. Nothing is executed.

Run from the repo copy (read-only):
  PYTHONPATH=$PWD/scripts/tools CARINA_ASSETS=<archives> TMPDIR=<scratch> \
      python3 -B scripts/tools/selftest/test_carina_seed.py
The archives are located by ``CARINA_ASSETS``, one per platform.
"""
import hashlib
import os
import pathlib
import tarfile
import tempfile
import unittest
import zipfile

from carina_selfhost import verify_seed

LINUX, WINDOWS = "linux-x86_64", "windows-x86_64"
EXE = {LINUX: "novac", WINDOWS: "novac.exe"}
SUFFIX = {LINUX: ".tar.gz", WINDOWS: ".zip"}
REJECTED = (ValueError, OSError)


def sha256(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


def member_sha256(archive, platform):
    """Digest of the executable inside the genuine archive, taken independently."""
    member = f"nova-carina-0.2.4-{platform}/{EXE[platform]}"
    if platform == WINDOWS:
        with zipfile.ZipFile(archive) as z:
            return hashlib.sha256(z.read(member)).hexdigest()
    with tarfile.open(archive, "r:gz") as t:
        return hashlib.sha256(t.extractfile(member).read()).hexdigest()


def snapshot(root):
    return {str(p.relative_to(root)): (p.stat().st_size, p.stat().st_mtime_ns)
            for p in sorted(root.rglob("*"))}


class VerifySeed(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.assets = pathlib.Path(os.environ["CARINA_ASSETS"]).resolve()
        cls.archive = {p: cls.assets / f"nova-carina-0.2.4-{p}{SUFFIX[p]}" for p in EXE}

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="carina-seed-test-")
        self.addCleanup(self.tmp.cleanup)
        self.work = pathlib.Path(self.tmp.name)
        self.dest = self.work / "seed"
        self.before = snapshot(self.assets)

    def tearDown(self):
        self.assertEqual(snapshot(self.assets), self.before, "archive directory was modified")

    def check_ok(self, platform):
        exe = verify_seed(self.archive[platform], platform, self.dest)
        self.assertIsInstance(exe, pathlib.Path)
        self.assertEqual(exe, self.dest / EXE[platform])
        self.assertEqual(sha256(exe), member_sha256(self.archive[platform], platform))
        self.assertEqual([p.name for p in self.dest.iterdir()], [EXE[platform]])

    def check_refused(self, archive, platform):
        with self.assertRaises(REJECTED):
            verify_seed(archive, platform, self.dest)
        self.assertFalse(self.dest.exists() and any(self.dest.iterdir()), "refused call left files")

    def test_genuine_linux(self):
        self.check_ok(LINUX)

    def test_genuine_windows(self):
        self.check_ok(WINDOWS)

    def test_one_byte_mutation(self):
        for platform in EXE:
            data = bytearray(self.archive[platform].read_bytes())
            for offset in (0, len(data) // 2, len(data) - 1):
                with self.subTest(platform=platform, offset=offset):
                    data[offset] ^= 1
                    mutant = self.work / self.archive[platform].name
                    mutant.write_bytes(data)
                    data[offset] ^= 1
                    self.assertNotEqual(sha256(mutant), sha256(self.archive[platform]))
                    self.check_refused(mutant, platform)

    def test_foreign_platform(self):
        self.check_refused(self.archive[LINUX], WINDOWS)
        self.check_refused(self.archive[WINDOWS], LINUX)

    def test_unknown_platform(self):
        for platform in ("darwin-arm64", "", None):
            with self.subTest(platform=platform):
                self.check_refused(self.archive[LINUX], platform)

    def test_occupied_dest(self):
        self.dest.mkdir()
        (self.dest / "keep.txt").write_bytes(b"owner data")
        (self.work / "keep.txt").write_bytes(b"neighbour data")
        with self.assertRaises(REJECTED):
            verify_seed(self.archive[LINUX], LINUX, self.dest)
        self.assertEqual((self.dest / "keep.txt").read_bytes(), b"owner data")
        self.assertEqual(sorted(p.name for p in self.dest.iterdir()), ["keep.txt"])
        self.assertEqual((self.work / "keep.txt").read_bytes(), b"neighbour data")

    def test_missing_archive(self):
        self.check_refused(self.work / "missing.tar.gz", LINUX)
        self.check_refused(self.work, LINUX)


if __name__ == "__main__":
    unittest.main(verbosity=2)
