from pathlib import Path
import os
import shutil
import subprocess
import sys
import tempfile

root = Path(os.environ["NOVA_REPO_ROOT"]).resolve()
guard = root / "scripts/guards/check-vela-wait-discipline.sh"
carrier = Path("spec_tests/conformance/standalone/wait_rules_codegen.nv")
mode = sys.argv[1]
with tempfile.TemporaryDirectory() as scratch:
    tree = Path(scratch)
    runtime = tree / "compiler-codegen/nova_rt"
    runtime.mkdir(parents=True)
    for source in (root / "compiler-codegen/nova_rt").iterdir():
        if source.is_file() and source.suffix in {".c", ".h"}:
            shutil.copyfile(source, runtime / source.name)
    (tree / carrier).parent.mkdir(parents=True)
    shutil.copyfile(root / carrier, tree / carrier)
    if mode == "forbidden_wake":
        (runtime / "probe.c").write_text("void probe(void) { nova_sched_wake(scope, slot); }\n")
    args = [] if mode == "strict_without_compiler" else ["--runtime-only"]
    env = {**os.environ, "NOVA_BIN": str(tree / "missing-nova")}
    result = subprocess.run(["bash", str(guard), str(tree), *args], env=env,
                            capture_output=True, text=True)
    print(result.stdout + result.stderr, end="")
    expected = 0 if mode == "source_without_compiler" else 1
    assert result.returncode == expected
    if mode == "strict_without_compiler":
        assert "компилятор не собран" in result.stderr
    if mode == "forbidden_wake":
        assert "wake_by_slot: 1 >" in result.stderr
