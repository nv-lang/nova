"""Run independent contract examples with a pinned Oracle binary."""
import os
from pathlib import Path
import subprocess
import sys

nova = Path(sys.argv[1]).resolve()
work = Path(sys.argv[2]).resolve()
work.mkdir(exist_ok=False)

def run(label, src, modes=(), verify=False):
    folder = work / label
    folder.mkdir()
    (folder / "nova.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\n')
    (folder / "demo.nv").write_text("module demo\n" + src + "\n")

    def command(name, argv):
        result = subprocess.run(argv, cwd=folder, capture_output=True, text=True,
                                timeout=60, env=dict(os.environ, NOVA_SMT_BACKEND="z3"))
        (folder / (name + ".log")).write_text(result.stdout + result.stderr)
        return result

    codes = {}
    check = command("check", [nova, "check", "demo.nv"])
    codes["check"] = check.returncode
    if not check.returncode:
        if verify:
            codes["verify"] = command("verify", [nova, "check", "demo.nv", "--verify"]).returncode
        for mode in modes:
            build = command(mode, [nova, "build", "demo.nv", "--contracts=" + mode, "-o", "demo"])
            if build.returncode:
                codes[mode] = "build " + str(build.returncode)
            else:
                result = command(mode + "-run", [folder / "demo"])
                codes[mode] = (result.returncode, result.stdout.strip())
    print(label, codes, flush=True)

both = ("checked", "optimized")
box = """type Counter { mut n int }
fn bump(mut c Counter) -> int
    ensures CONDITION
{
    mut other = c
    other.n += 1
    c.n
}
fn main() Io -> () {
    mut c = Counter { n: 10 }
    println(bump(c))
    println(c.n)
}"""
for label, condition in [
    ("field", "result == old(c.n) + 1"),
    ("field_false", "result == old(c.n)"),
    ("object", "result == old(c).n"),
    ("object_false", "result == old(c).n + 1"),
]:
    run(label, box.replace("CONDITION", condition), both)

overload = """type Counter { mut n int }
fn valid(c Counter) -> bool => c.n > 0
fn valid(mut c Counter) -> bool {
    c.n += 1
    c.n > 0
}
fn observe(MODEc Counter) -> int
    #debug requires valid(c)
{ c.n }
fn main() Io -> () {
    MODEc = Counter { n: 10 }
    println(observe(c))
    println(c.n)
}"""
for mode in ("mut", "ro"):
    run("overload_" + mode, overload.replace("MODEc Counter", ("mut " if mode == "mut" else "") + "c Counter").replace("MODEc =", mode + " c ="), both)

for attr in ("", "#trusted"):
    run("ffi" + attr, attr + """
extern "C" fn abs(x i32) -> i32
    ensures result >= 0
fn main() -> () {}
""")

reverse = overload.splitlines()
readonly = reverse.pop(1)
reverse.insert(5, readonly)
for mode in ("mut", "ro"):
    run("reverse_" + mode, "\n".join(reverse).replace("MODEc Counter", ("mut " if mode == "mut" else "") + "c Counter").replace("MODEc =", mode + " c ="), both)

for op, condition in [
    ("forall", "forall i in 0..xs.len() : xs[i] < limit"),
    ("exists", "exists i in 0..xs.len() : xs[i] < limit"),
    ("all", "xs.all(|x| x < limit)"),
    ("any", "xs.any(|x| x < limit)"),
]:
    for case, values in [("empty", "new(0)"), ("mixed", "of(1, 4)"), ("small", "of(1, 2)")]:
        run(op + "_" + case, """import std.collections.vec_seq
fn accept(xs []int, limit int) -> int
    requires CONDITION
{ xs.len() }
fn main() Io -> () {
    ro xs = Vec[int].VALUES
    println(accept(xs, 3))
}""".replace("CONDITION", condition).replace("VALUES", values), ["checked"], case == "mixed")
