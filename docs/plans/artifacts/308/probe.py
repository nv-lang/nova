"""Run plan 308 syntax probes in an empty session scratch directory."""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys

oracle, carina, output = map(lambda arg: Path(arg).resolve(), sys.argv[1:])
output.mkdir(exist_ok=False)
os.environ["NOVA_SMT_BACKEND"] = "z3"
print("Carina SHA256", hashlib.sha256(carina.read_bytes()).hexdigest())
base = "fn f(x int) -> int"
good = base + " ensures result == x { x }"
bad = base + " ensures result > x { x }"
lemma = "lemma eq(x int)\n    ensures result == x\n=> x"
opaque = "#opaque #pure\nfn ident(x int) -> int => x"
samples = {
    "plain": base + " { x }",
    "requires": base + " requires x >= 0 { x }",
    "ensures": good,
    "old": "fn f(mut x int) -> int ensures result == old(x) + 1 { x += 1\n x }",
    "invariant": base + " { mut i = 0\n while i < x invariant i >= 0 { i += 1 }\n i }",
    "assert": base + " { assert(x >= 0)\n x }",
    "debug": base + " #debug requires x >= 0 { x }",
    "decreases": base + " decreases x { x }",
    "lemma": lemma,
    "apply": lemma + "\n" + base + " { apply eq(x)\n x }",
    "calc": base + " { calc {\n x;\n == x;\n }\n x }",
    "ghost_ro": base + " { ghost ro y = x\n x }",
    "ghost_mut": base + " { ghost mut y = x\n x }",
    "assert_static": base + " { assert_static x == x\n x }",
    "assume": base + " { assume x >= 0\n x }",
    "opaque": opaque,
    "fuel": "#fuel(2) " + opaque,
    "reveal": opaque + "\n" + base + " { reveal ident\n ident(x) }",
    "verify_false": "#verify\n" + bad,
    "must_verify_module": "#must_verify_module\nmodule demo\n" + bad,
    "proof_budget": "#proof_budget(timeout_ms: 5000, vc_count_max: 100)\nmodule demo\n" + good,
}
for name in ("verify", "unverified", "pure", "trusted", "nooverflow", "verify_timeout(1000)", "must_verify"):
    samples[name] = "#" + name + "\n" + good
for q in ("forall", "exists"):
    samples[q] = "fn f(xs []int) -> int requires " + q + " i in 0..xs.len() : xs[i] >= 0 { 0 }"

for name, source in samples.items():
    folder = output / name
    folder.mkdir()
    (folder / "nova.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\n')
    source = source.replace(" {", "\n{").replace("calc\n{", "calc {")
    if "module demo" not in source:
        source = "module demo\n" + source
    (folder / "demo.nv").write_text(source + "\n")
    results = []
    for label, cmd in (("oracle", [oracle]), ("verify", [oracle]), ("carina", [carina])):
        args = cmd + ["check", "demo.nv"] + (["--verify"] if label == "verify" else [])
        run = subprocess.run(args, cwd=folder, capture_output=True, text=True, timeout=30)
        log = run.stdout + run.stderr
        (folder / (label + ".log")).write_text(log)
        codes = sorted(set(re.findall(r"\b[EW](?:\d{4}|_[A-Z_0-9]+)\b", log)))
        results.append(str(run.returncode) + "".join("/" + c for c in codes))
    print(name, *results)
