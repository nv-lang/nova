"""D532 acceptance probes. Run on a candidate or use --baseline before implementation."""
from pathlib import Path
import argparse
import subprocess
import tempfile

ENUM = """module probe
type Status enum Planned = 30 | Active = -1 | Done = 4
fn describe(s Status) -> str => match s {
    Planned => "planned"
    Active => "active"
    Done => "done"
}
"""
MANUAL = ENUM + """fn main() Io -> () {
    for s in [Planned, Active, Done] { println(describe(s)) }
}
"""
STATIC = ENUM + """fn main() Io -> () {
    for v in Status.variants {
        println(v.name)
        println(describe(v.value))
    }
}
"""
REFLECT = ENUM.replace('type Status', 'import std.reflect.{Reflect}\n#impl(Reflect)\ntype Status') + """fn main() Io -> () {
    match Status.reflect() {
        Sum(_, _, variants) => {
            for pair in variants {
                ro (name, shape) = pair
                match shape { Unit => println(name), _ => println("payload") }
            }
        }
        _ => println("not a sum")
    }
}
"""
PRESENT = """module probe
#attr(variant)
type Caption { label str }
type Status enum
    | #caption(label: "Waiting") Planned
    | #caption(label: "Working") Active
fn main() Io -> () {
    for v in Status.variants { println(v.caption.label) }
}
"""
PAYLOAD = """module probe
type Event enum
    | Empty
    | Message(str)
    | Point { left int, right int }
fn main() Io -> () {
    for v in Event.variants {
        println(v.name)
        for f in v.fields { println("field") }
    }
}
"""
BAD = PAYLOAD.replace('for f in v.fields { println("field") }', 'ro bad = v.value')
ALIAS = """module probe
import domain.{State as Ticket}
fn main() Io -> () {
    for v in Ticket[int].variants {
        println(v.name)
        for f in v.fields { println(f.name) }
    }
}
"""
DOMAIN = """module domain
priv(file) type PrivateState enum PrivateMarker
export type State[T] enum
    | Idle
    | Ready { priv secret T, result T }
"""
CONTROLS = """module probe
type Entry { variants []str }
fn Entry @variants() -> []str => ["method"]
fn main() Io -> () {
    ro entry = Entry { variants: ["field"] }
    for value in entry.variants { println(value) }
    for value in entry.variants() { println(value) }
    for f in Entry.fields { println(f.name) }
}
"""
GENERICS = """module probe
import domain.{State as Ticket}
fn show(n int) Io -> () { println("int") }
fn show(s str) Io -> () { println("str") }
fn main() Io -> () {
    for v in Ticket[int].variants {
        for f in v.fields {
            ro item f.type = 1
            show(item)
        }
    }
    for v in Ticket[str].variants {
        for f in v.fields {
            ro item f.type = "text"
            show(item)
        }
    }
}
"""
CROSS = """module probe
import domain.{State as Ticket}
type Task { title str }
fn main() Io -> () {
    ro task = Task { title: "work" }
    for f in task.type.fields {
        for v in Ticket[int].variants {
            println(task[f])
            println(v.name)
            for inner in v.fields { println(inner.name) }
        }
        println(f.name)
    }
}
"""

PRIVATE = """module probe
import domain.{PrivateState}
fn main() Io -> () {
    for v in PrivateState.variants { println(v.name) }
}
"""
OUTSIDE = ENUM + """fn main() -> () {
    ro invalid = Status.variants
}
"""

CASES = [
    ("private", PRIVATE, ("E_FILE_PRIV_LEAK", "PrivateState.variants")),
    ("outside", OUTSIDE, ("E_VARIANT_DESCRIPTOR_SCOPE", "Status.variants")),
    ("ordinary", CONTROLS, ["field", "method", "variants"]),
    ("specializations", GENERICS, ["int", "str"]),
    ("nested", CROSS, ["work", "Idle", "work", "Ready", "result", "title"]),
    ("manual", MANUAL, ["planned", "active", "done"]),
    ("reflection", REFLECT, ["Planned", "Active", "Done"]),
    ("typed", STATIC, ["Planned","planned","Active","active","Done","done"]),
    ("attribute", PRESENT, ["Waiting","Working"]),
    ("payload", PAYLOAD, ["Empty","Message","field","Point","field","field"]),
    ("alias", ALIAS, ["Idle","Ready","result"]),
    ("invalid", BAD, ("E_VARIANT_VALUE_PAYLOAD", "v.value")),
]


def run(root, *args):
    return subprocess.run(args, cwd=root, capture_output=True, timeout=240, encoding="utf8", errors="replace")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    failures = []
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        run(root, "git", "init", "-q").check_returncode()
        (root / "src").mkdir()
        (root / "nova.toml").write_text('[package]\nname = "probe"\nversion = "0.1.0"\n[lib]\nsrc = "src"\n'
                                        '[[bin]]\nname = "probe"\npath = "src/probe.nv"\n', encoding="utf8")
        (root / "src/domain.nv").write_text(DOMAIN, encoding="utf8")
        for name, program, expected in CASES:
            path = "src/probe.nv"
            (root / path).write_text(program, encoding="utf8")
            check = run(root, "nova", "check", path, "--strict-effects")
            log = check.stdout + check.stderr
            outcome = f"check={check.returncode}"
            if isinstance(expected, tuple):
                code, token = expected
                line = program[:program.index(token)].count("\n") + 1
                ok = check.returncode == 1 and any(
                    f":{line}:" in s and f"[{code}]" in s for s in log.splitlines())
            else:
                ok = False
                if check.returncode == 0:
                    build = run(root, "nova", "build", "--toolchain", "clang", path, "-o", name)
                    outcome += f" build={build.returncode}"
                    log = build.stderr + build.stdout
                    if build.returncode == 0:
                        exe = root / name
                        result = run(root, exe if exe.exists() else exe.with_suffix(".exe"))
                        outcome += f" run={result.returncode} {result.stdout.splitlines()}"
                        log = result.stderr
                        ok = result.returncode == 0 and result.stdout.splitlines() == expected
            print(name, outcome, "PASS" if ok else "UNMET", flush=True)
            if not ok:
                print(next((s for s in log.splitlines() if "error:" in s), log[:180]), flush=True)
                if not args.baseline or name in ("manual", "reflection", "ordinary"):
                    failures.append(name)
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
