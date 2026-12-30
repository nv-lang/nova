# SPDX-License-Identifier: MIT OR Apache-2.0
"""Use the examples' tagged HTTP and Compress sources for the package sweep."""
from pathlib import Path
import re
import subprocess
import tomllib


def pins(lock):
    packages = tomllib.loads(lock.read_text(encoding="utf-8"))["package"]
    for name in ("http", "compress"):
        matches = [p for p in packages if p["name"] == name]
        if len(matches) != 1:
            raise ValueError(f"Expected one lock entry for {name}, found {len(matches)}")
        entry = matches[0]
        url = f"https://github.com/nv-lang/nova-{name}"
        if entry["source"] != "git" or entry["git"] != url:
            raise ValueError(f"Unexpected source for {name}")
        version, commit = entry["version"], entry["commit"]
        if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version) or not re.fullmatch("[0-9a-f]{40}", commit):
            raise ValueError(f"Invalid release pin for {name}")
        yield name, url, f"v{version}", commit


def checkout(dest, url, tag, commit):
    dest.mkdir()
    git = ["git", "-C", str(dest)]
    subprocess.run([*git, "init", "-q"], check=True)
    subprocess.run([*git, "fetch", "--depth=1", url, f"refs/tags/{tag}"], check=True)
    actual = subprocess.check_output([*git, "rev-parse", "FETCH_HEAD^{commit}"], text=True).strip()
    if actual != commit:
        raise ValueError(f"{url} {tag} resolves to {actual}, lock requires {commit}")
    subprocess.run([*git, "checkout", "--detach", commit], check=True)
    print(f"{dest.name} {tag} {commit}", flush=True)


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[2]
    for name, url, tag, commit in list(pins(root / "examples/nova.lock.toml")):
        checkout(root.parent / f"nova-{name}", url, tag, commit)
