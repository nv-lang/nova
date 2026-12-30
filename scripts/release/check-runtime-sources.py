# SPDX-License-Identifier: MIT OR Apache-2.0
"""Compare runtime C sources and headers shipped in Oracle preview archives."""
from pathlib import Path
import sys


def sources(root):
    return {path.relative_to(root) for path in root.rglob("*")
            if path.suffix in (".c", ".h") and path.is_file()}


def windows_file(path):
    # Keep in sync with scripts/package-release.ps1, sections 3a to 3d.
    return (len(path.parts) == 1 or path.parts[:2] == ("libuv", "include")
            or path.parent.as_posix() in ("libuv/src", "libuv/src/win"))


def verify(platform, source, package):
    windows = platform == "windows-x86_64"
    expected = sources(source)
    if windows:
        expected = {p for p in expected if windows_file(p)}
    actual = sources(package)
    if not expected or actual != expected:
        raise ValueError(f"{platform}: runtime inventory mismatch, "
                         f"missing={sorted(expected - actual)}, extra={sorted(actual - expected)}")
    for path in sorted(expected):
        original = (source / path).read_bytes()
        shipped = (package / path).read_bytes()
        if windows:
            original = original.replace(b"\r\n", b"\n")
            shipped = shipped.replace(b"\r\n", b"\n")
        if shipped != original:
            raise ValueError(f"{platform}: runtime content mismatch in {path}")
    print(f"{platform}: verified {len(expected)} runtime C sources and headers")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    verify(sys.argv[1], Path("compiler-codegen/nova_rt"), Path(sys.argv[2]))
