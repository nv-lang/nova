# SPDX-License-Identifier: MIT OR Apache-2.0
"""Exercise the platform-specific runtime inventories used by oracle-preview."""
from pathlib import Path
import runpy
import tempfile
import unittest

VERIFY = runpy.run_path(str(Path(__file__).resolve().parents[2] /
                            "release/check-runtime-sources.py"))["verify"]


class RuntimeSources(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.ref = Path(temp.name) / "ref"
        self.out = Path(temp.name) / "out"
        for root in (self.ref, self.out):
            for name in ("runq.h", "libuv/src/win/core.c", "libuv/src/core.c", "libuv/include/uv.h"):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"int version;\n")

    def test_platform_subset(self):
        unix = self.ref / "libuv/src/unix/core.c"
        unix.parent.mkdir()
        unix.write_bytes(b"int unix_only;\n")
        VERIFY("windows-x86_64", self.ref, self.out)
        for platform in ("linux-x86_64", "macos-arm64", "macos-x86_64", "src"):
            with self.assertRaisesRegex(ValueError, "inventory mismatch"):
                VERIFY(platform, self.ref, self.out)

    def test_content(self):
        header = self.out / "libuv/include/uv.h"
        header.write_bytes(b"int version;\r\n")
        VERIFY("windows-x86_64", self.ref, self.out)
        with self.assertRaisesRegex(ValueError, "content mismatch"):
            VERIFY("src", self.ref, self.out)
        header.write_bytes(b"int changed;\r\n")
        with self.assertRaisesRegex(ValueError, "content mismatch"):
            VERIFY("windows-x86_64", self.ref, self.out)

    def test_extra_source(self):
        (self.out / "stale.c").write_bytes(b"int stale;\n")
        with self.assertRaisesRegex(ValueError, "inventory mismatch"):
            VERIFY("linux-x86_64", self.ref, self.out)


if __name__ == "__main__":
    unittest.main()
