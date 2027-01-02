"""Count contract syntax candidates in committed Nova files, excluding peer tests."""
from collections import Counter
from io import BytesIO
from pathlib import Path
import argparse
import re
import subprocess
import sys

cli = argparse.ArgumentParser(description=__doc__)
cli.add_argument("cache", type=Path)
cli.add_argument("--ast", type=Path, help="path to the compiled declarations.rs helper")
cli.add_argument("--details", action="store_true", help="list assertions after immutable bindings on stderr")
options = cli.parse_args()
if options.details and not options.ast:
    cli.error("--details requires --ast")
ast = options.ast.resolve() if options.ast else None
fields = "fn requires with_pre multiple ensures ensures_fail debug message entry_assert both after_ro after_ro_pre".split()

def git(root, *args):
    return subprocess.check_output(["git", "-C", root, *args], text=True).strip()

def scan(root, rev, path):
    names = git(root, "ls-tree", "-r", "--name-only", rev, "--", path).splitlines()
    files = [n for n in names if n.endswith(".nv") and not n.endswith("_test.nv")]
    if not files:
        return
    matches = Counter()
    affected = Counter()
    batch = subprocess.run(["git", "-C", root, "cat-file", "--batch"],
        input="".join(f"{rev}:{n}\n" for n in files).encode(), capture_output=True, check=True)
    data = BytesIO(batch.stdout)
    for name in files:
        size = int(data.readline().split()[-1])
        src = data.read(size).decode()
        assert data.read(1) == b"\n"
        if ast:
            if re.search(r"(?m)^// EXPECT_(?:COMPILE|RUNTIME|STD|EXIT|TIMEOUT)", "\n".join(src.splitlines()[:30])):
                matches["fixtures"] += 1
                affected["fixtures"] += 1
                continue
            proc = subprocess.run([ast, name] if options.details else [ast], input=src, text=True, capture_output=True)
            if proc.returncode == 2:
                print(name, proc.stderr.strip(), file=sys.stderr)
                matches["parse_errors"] += 1
                affected["parse_errors"] += 1
                continue
            proc.check_returncode()
            if proc.stderr:
                print(proc.stderr, end="", file=sys.stderr)
            row = dict(zip(fields, map(int, proc.stdout.split()), strict=True))
            matches.update(row)
            affected.update(k for k, v in row.items() if v)
            continue
        src = re.sub(r'//[^\n]*|"(?:[^"\\]|\\.)*"|`[^`]*`', ' ', src)
        hits = re.findall(r'(?<![\w.@])(?:#(?:verify_timeout|verify|must_verify_module|must_verify|proof_budget|pure|trusted|opaque|unverified|fuel|nooverflow|debug)|requires|ensures|invariant|decreases|assert_static|assume|lemma|ghost(?=\s+(?:ro|mut)\b)|apply(?=\s+\w)|reveal(?=\s+\w)|calc(?=\s*\{)|forall|exists(?=\s+\w+\s+in\b)|old(?=\()|assert(?=\())\b', src)
        matches.update(hits)
        affected.update(set(hits))
    print(root.parent.name if root.name == rev else root.name, rev[:10], path, len(files),
          " ".join(f"{k}={v}/{affected[k]}" for k,v in sorted(matches.items())))

for path in ("std/src", "novac/src", "examples", "spec_tests", "nova_tests/contracts"):
    if ast and path in ("spec_tests", "nova_tests/contracts"):
        continue
    scan(Path.cwd(), "9b60c1190", path)
pins = {
    "alula": "9703ea14df", "compress": "3d7d01932f", "duckdb": "674b12aac4",
    "http": "7f268fc3ca", "polaris": "be7a0e7f10", "postgres": "fb02fbeeb9",
    "socks": "51c99a36d1", "tls": "f788b2623e",
}
for package, pin in pins.items():
    repos = sorted(options.cache.glob(f"nova-{package}-*"))
    copies = [d for repo in repos for d in repo.glob(pin + "*") if (d / ".git").exists()]
    if not copies:
        print(package, pin, "missing checkout")
        continue
    chosen = copies[0]
    scan(chosen, git(chosen, "rev-parse", pin), "src")
