"""Run UI009 probes against a Nova executable on PATH. No NovaUI required."""
from pathlib import Path
import argparse
import subprocess
import tempfile

EMPTY = '''module probe
type Empty {}
fn load() Io -> Empty { println("load"); Empty {} }
fn main() Io -> () {
    ro task = load()
}
'''
BOUND = EMPTY.replace("ro task = load()", """ro task = load()
    for f in task.type.fields { println(f.name) }""")
INLINE = BOUND.replace("ro task = load()\n    ", "").replace("task.type", "load().type")
PAIR = '''module probe
type Task { title str }
type Other { title str }
fn main() Io -> () {
    ro before = Task { title: "old" }
    ro after = Task { title: "new" }
    for f in Task.fields {
        println(before[f])
        println(after[f])
    }
}
'''
META = '''module probe
type Task { title str }
fn main() Io -> () {
    for f in Task.fields { println(f.name) }
}
'''


DOMAIN = '''module domain
export type Task priv {
    pub ro title str
    token str
}
export type Vault priv { secret str }
export fn sample() -> Task => { title: "public", token: "hidden" }
'''
PUBLIC = '''module probe
import domain.{Task, Vault, sample}
fn main() Io -> () {
    ro task = sample()
    println(task.title)
}
'''
VISIBLE = PUBLIC.replace("    println(task.title)", """    for f in Task.fields {
        println(f.name)
        println(task[f])
    }
    for g in Vault.fields { println(g.name) }""")
INDEX = '''module probe
type Task { title str }
fn Task @index(i int) -> str => "index"
fn fields(t Task) -> []str => [t.title]
fn main() Io -> () {
    ro task = Task { title: "field" }
    ro f = 0
    println(task[f])
    ro xs = [task]
    println(xs[f].title)
    for v in fields(task) { println(v) }
}
'''
BOTH = INDEX.replace("    ro f = 0", """    for field in Task.fields { println(task[field]) }
    ro f = 0""")
NESTED = '''module probe
type Task { left str, right str }
type Row { name str }
fn main() Io -> () {
    ro task = Task { left: "L", right: "R" }
    ro row = Row { name: "N" }
    for f in task.type.fields {
        for g in Row.fields {
            println(task[f])
            println(row[g])
        }
        println(task[f])
    }
}
'''


WRONG = PAIR.replace("after = Task", "after = Other")


LIBRARY = """module library
export fn inspect[T](obj T) -> int {
    mut n = 0
    for f in obj.type.fields { n += 1 }
    return n
}
"""
CALLER = """module probe
import library.{inspect}
type Local priv { pub ro label str, secret str }
fn main() Io -> () {
    ro local = Local { label: "ok", secret: "hidden" }
    println(inspect(local))
}
"""
OVERLOAD = """module probe
type Mixed { first int, second str }
fn use_value(n int) -> () {}
fn use_value(s str) Io -> () { println(s) }
fn main() -> () {
    ro obj = Mixed { first: 1, second: "value" }
    for f in obj.type.fields { use_value(obj[f]) }
}
"""
ALIAS = VISIBLE.replace("Task, Vault", "Task as Ticket, Vault").replace("Task.fields", "Ticket.fields")

QUALIFIED = VISIBLE.replace("Task.fields", "domain.Task.fields").replace(
    "import domain.{Task, Vault, sample}", "import domain\nimport domain.{Vault, sample}")
GENERIC = """module probe
type Box[T] { content T }
fn main() Io -> () {
    for f in Box[int].fields { println(f.name) }
}
"""


def line_of(source, text):
    return next(f":{n}:" for n, line in enumerate(source.splitlines(), 1) if text in line)


def verify(root, name, source, output=None, diagnostic=()):
    path = "src/probe.nv"
    (root / path).write_text(source, encoding="utf8")

    def invoke(*args):
        return subprocess.run(args, cwd=root, capture_output=True, timeout=240,
                              encoding="utf8", errors="replace")

    checked = invoke("nova", "check", path, "--strict-effects")
    log = checked.stdout + checked.stderr
    if diagnostic:
        ok = checked.returncode == 1 and all(part in log for part in diagnostic)
    else:
        ok = checked.returncode == 0
        if ok:
            built = invoke("nova", "build", "--toolchain", "clang", path, "-o", name)
            ok = built.returncode == 0
            log = built.stdout + built.stderr
        if ok:
            binary = root / name
            result = invoke(binary if binary.exists() else binary.with_suffix(".exe"))
            ok = result.returncode == 0 and result.stdout.splitlines() == output
            log = result.stdout + result.stderr
    print(name, "PASS" if ok else "FAIL", flush=True)
    if not ok:
        print(log[:500])
    return ok


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--controls", action="store_true",
                        help="run only existing language features")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        subprocess.run(["git", "init", "-q"], cwd=root, check=True)
        (root / "src").mkdir()
        (root / "nova.toml").write_text(
            '[package]\nname = "probe"\nversion = "0.1.0"\n[lib]\nsrc = "src"\n'
            '[[bin]]\nname = "probe"\npath = "src/probe.nv"\n', encoding="utf8")
        (root / "src/domain.nv").write_text(DOMAIN, encoding="utf8")
        (root / "src/library.nv").write_text(LIBRARY, encoding="utf8")
        cases = [
            ("qualified", QUALIFIED, ["title", "public"]),
            ("generic", GENERIC, ["content"]),
            ("library", CALLER, ["1"]),
            ("alias", ALIAS, ["title", "public"]),
            ("overload", OVERLOAD, None, ("E_UNDECLARED_TRANSITIVE_EFFECT", "Io", "use_value")),
            ("control_public", PUBLIC, ["public"]),
            ("control_private", PUBLIC.replace("task.title", "task.token"), None,
             ("E_FIELD_MODULE_PRIVATE", "Task.token", ":5:")),
            ("control_index", INDEX, ["index", "field", "field"]),
            ("visible", VISIBLE, ["title", "public"]),
            ("both", BOTH, ["field", "index", "field", "field"]),
            ("nested", NESTED, ["L", "N", "L", "R", "N", "R"]),
            ("control", EMPTY, ["load"]),
            ("control_effect", EMPTY.replace("main() Io", "main()"), None,
             ("E_UNDECLARED_TRANSITIVE_EFFECT", "load", "Io")),
            ("bound", BOUND, ["load"]),
            ("bound_effect", BOUND.replace("main() Io", "main()"), None,
             ("E_UNDECLARED_TRANSITIVE_EFFECT", "load", "Io")),
            ("inline", INLINE, None, ("ro task = load()",)),
            ("metadata", META, ["title"]),
            ("pair", PAIR, ["old", "new"]),
            ("wrong_owner", WRONG, None,
             ("E_FIELD_DESCRIPTOR_SCOPE", "Task", "Other", "after[f]", line_of(WRONG, "after[f]"))),
        ]
        selected = [case for case in cases if not args.controls or case[0].startswith("control")]
        passed = sum(verify(root, *case) for case in selected)
        print(f"{passed}/{len(selected)} passed")
        return int(passed != len(selected))


if __name__ == "__main__":
    raise SystemExit(main())
