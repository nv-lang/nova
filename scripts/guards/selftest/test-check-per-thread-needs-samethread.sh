#!/usr/bin/env bash
# Test the guard's command-line contract for docs/plans/279-mn-safety-via-effects.md.
# Exercise actual exit codes and the complete list of locations in a private tree.
set -euo pipefail
guard="$(cd "$(dirname "$0")/.." && pwd)/check-per-thread-needs-samethread.py"
case "$(uname -s)" in
    MINGW*|MSYS*) py=python ;;
    *) py=python3 ;;
esac
"$py" - "$guard" "${TMPDIR:-}" <<'PY'
from pathlib import Path
import subprocess
import sys
import tempfile

guard = Path(sys.argv[1])
checks = []


def check(arg, expected, *, runner=None):
    cmd = runner if runner is not None else [sys.executable, guard]
    result = subprocess.run([*cmd, arg], capture_output=True, encoding="utf-8", errors="replace")
    if result.returncode != expected:
        raise SystemExit(f"{arg}: expected {expected}, got {result.returncode}\n"
                         f"{result.stdout}{result.stderr}")
    checks.append(arg)
    return result.stdout, result.stderr


with tempfile.TemporaryDirectory(prefix="nova e5 ", dir=sys.argv[2] or None) as tmp:
    root = Path(tmp)
    for path, message in [(root, "no .nv sources"), (root / "missing", "ERROR E5")]:
        _, err = check(path, 2)
        if message not in err:
            raise SystemExit(f"missing diagnostic for {path}: {err}")

    (root / ".git").mkdir()
    (root / ".git" / "ignored.nv").write_bytes(b"#same_thread")
    (root / "note.txt").write_bytes(b"#per_thread")
    sub = root / "two words"
    sub.mkdir()
    sample = sub / "example.nv"
    clean = b"""// #per_thread\n'"' "#same_thread" `#per_thread`\n#same_thread_extra\n"""
    sample.write_bytes(clean)
    out, err = check(root, 0)
    if err or "scanned 1 .nv files" not in out:
        raise SystemExit(f"unexpected scan of clean tree: {out}{err}")

    sample.write_bytes(clean + b"#per_thread\n# same_thread\n")
    out, err = check(root, 1)
    file = sample.relative_to(root)
    if out or err.splitlines()[1:] != [f"{file}:4: #per_thread", f"{file}:5: #same_thread"]:
        raise SystemExit(f"wrong attributes, files or line numbers: {out}{err}")
    sample.write_bytes(clean)
    check(root, 0)
    check("--self-test", 0)

    # A successful visit to another file must not hide failed directory
    # traversal or a read error. Inject both at the Python audit boundary
    # so this also works as root and without symlink privileges on Windows.
    (root / "other.nv").write_bytes(b"// clean")
    inject = """
import runpy, sys
event, target = sys.argv[1:3]
sys.argv = sys.argv[3:]
def deny(name, args):
    if name == event and str(args[0]) == target:
        raise PermissionError("injected " + event)
sys.addaudithook(deny)
runpy.run_path(sys.argv[0], run_name="__main__")
"""
    for event, target in [("os.scandir", sub), ("open", sample)]:
        runner = [sys.executable, "-c", inject, event, target, guard]
        _, err = check(root, 2, runner=runner)
        if f"ERROR E5: injected {event}" not in err:
            raise SystemExit(f"lost scan error for {target}: {err}")

print(f"selftest check-per-thread-needs-samethread ok: {len(checks)} cases")
PY
