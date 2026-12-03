**English** | [Русский](language-tour.ru.md)

<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova language tour

Start with functions and variables, then try types, pattern matching,
methods, and error handling. The next examples cover modules,
effects, ownership, and concurrency.

The examples come from [`examples/tour`](../../examples/tour).
To run the first example from a repository checkout, enter the
`examples` directory and build `tour/hello.nv`.
[Installation and first run](quickstart.md)

## 1. Hello, functions, variables

`ro` declares a read-only binding (never reassigned); `mut` declares a
reassignable one. Types are inferred in almost all positions — write them
explicitly only where it helps a reader (a function signature, or a `mut`
binding whose initial value doesn't make the type obvious).

```nova
module tour.hello

fn add(a int, b int) -> int => a + b

fn main() Io {
    ro name = "Nova"                 // inferred: str
    mut count int = 0                // explicit type, still inferred-friendly
    count += 1
    println("Hello, ${name}! count=${count}, add(2,3)=${add(2, 3)}")
}
```

```text
Hello, Nova! count=1, add(2,3)=5
```

From the `examples` directory on Linux:

```bash
nova build tour/hello.nv -o hello
./hello
```

## 2. Types: records, sum types, Option/Result, generics

`type X { ... }` declares a **record** — a heap-allocated, GC-managed
reference type. A **sum type** requires the `enum` marker
(`type X enum A | B | C`, [D406](../../spec/decisions/02-types.md#d406-sum-type-синтаксис-через-enum-маркер-2026-07-01)) —
the older bare leading-`|` form is retired. `Option[T]`/`Result[T, E]` are
ordinary sum types from the prelude. `[T]` on a function introduces a
generic type parameter.

```nova
module tour.types

type Point { x f64, y f64 }

type Shape enum
    | Circle(f64)
    | Rectangle(f64, f64)

fn area(s Shape) -> f64 => match s {
    Circle(r)       => 3.14 * r * r
    Rectangle(w, h) => w * h
}

fn first[T](xs []T) -> Option[T] {
    if xs.len() == 0 { None } else { Some(xs[0]) }
}

fn main() Io {
    ro p = Point { x: 1.0, y: 2.0 }
    println("p = (${p.x}, ${p.y})")

    ro c = Circle(2.0)
    ro r = Rectangle(3.0, 4.0)
    println("area(circle)=${area(c)} area(rect)=${area(r)}")

    ro xs = []int.of(10, 20, 30)
    ro empty = []int.new()   // `.of()` requires >=1 arg; empty is `.new()`
    println("first(xs)=${first(xs)} first(empty)=${first(empty)}")
}
```

```text
p = (1, 2)
area(circle)=12.56 area(rect)=12
first(xs)=Some(10) first(empty)=None
```

## 3. Pattern matching

`match` supports literal patterns, guards (`n if n > 0`), and
sum-variant destructuring. `if <Pattern> = expr { } else { }` is Nova's
if-let form — it matches a single-arm pattern and binds inside the `if`,
falling to `else` on no match (there's no separate `if let` keyword).

```nova
module tour.patterns

type Shape enum
    | Circle(f64)
    | Square(f64)

fn describe(n int) -> str => match n {
    0          => "zero"
    n if n > 0 => "positive"
    _          => "negative"
}

fn area(s Shape) -> f64 => match s {
    Circle(r) => 3.14 * r * r
    Square(a) => a * a
}

fn main() Io {
    println("describe(0)=${describe(0)} describe(5)=${describe(5)} describe(-3)=${describe(-3)}")
    println("area(Circle(2.0))=${area(Circle(2.0))}")

    ro opts []Option[int] = [Some(1), None, Some(3)]
    mut total = 0
    mut missing = 0
    for o in opts {
        if Some(v) = o {
            total += v
        } else {
            missing += 1
        }
    }
    println("total=${total} missing=${missing}")
}
```

```text
describe(0)=zero describe(5)=positive describe(-3)=negative
area(Circle(2.0))=12.56
total=4 missing=1
```

## 4. Methods, protocols, property methods

A method is declared *outside* the type body: `fn Type [mut] @name(...) -> R`.
Inside the body, `@field` reads the receiver's field. **Properties by
arity** (D84/D409) let one name serve as both getter and setter: `@x() -> T`
reads, `mut @x(v T) -> @` writes and fluently returns the receiver (no
explicit `return self` needed — D409 makes it automatic). `protocol`
declares a structural interface; `#impl(...)` opts a type into one
explicitly (D186).

```nova
module tour.methods

type Counter value { mut n int }

fn Counter mut @inc() -> () {
    @n += 1
}

fn Counter @value() -> int => @n
fn Counter mut @value(v int) -> @ {
    @n = v   // fluent setter, receiver returned automatically
}

type Sized protocol {
    @size() -> int
}

type Box { items []int }
fn Box @size() -> int => @items.len()

fn sum_sizes[T Sized](a T, b T) -> int => a.size() + b.size()

fn main() Io {
    mut c = Counter { n: 0 }
    c.inc()
    c.inc()
    println("counter after two inc = ${c.value()}")

    ro c2 = c.value(100)   // fluent setter, returns @ (Counter)
    println("after fluent set = ${c2.value()}")

    ro b1 = Box { items: []int.of(1, 2, 3) }
    ro b2 = Box { items: []int.of(4, 5) }
    println("sum_sizes = ${sum_sizes(b1, b2)}")
}
```

```text
counter after two inc = 2
after fluent set = 100
sum_sizes = 5
```

## 5. Strings and formatting: `${}`, Display vs Debug

`"${expr}"` interpolates through the `Display` protocol (`@display`) —
plain, user-facing output. `"${expr:?}"` routes through `Debug` (`@debug`)
instead — the diagnostic form: a `str` gets quoted with escapes under
Debug but stays bare under Display; `int`/`bool` look the same either way.
`Option`/`Result` debug as `Some(v)`/`None`/`Ok(v)`/`Err(e)`.

```nova
module tour.strings_tour

fn main() Io {
    ro name = "Nova"
    ro n = 42
    println("hello ${name}, n=${n}")

    ro s = "hi"
    println("display=${s} debug=${s:?}")

    ro some = Some(7)
    ro none = None as Option[int]
    println("debug(some)=${some:?} debug(none)=${none:?}")
}
```

```text
hello Nova, n=42
display=hi debug="hi"
debug(some)=Some(7) debug(none)=None
```

A type can also opt into `#impl(Debug)` to get a compiler-derived
memberwise `TypeName { field: value }` rendering (see
[D229](../../spec/decisions/02-types.md) and
`spec_tests/conformance/d229_debug_format_spec.nv`) — verified there via
`nova test` and `assert`.

## 6. Collections: Vec, HashMap, iterators

`[]T` is a **syntactic alias** for `Vec[T]` — methods work directly on a
`[]T` value, no `.iter()` boilerplate required to call adapters. A
map-literal `[k: v, ...]` constructs a `HashMap[K, V]` directly (D108).
`Option`/`Result` have real monadic `flat_map` (bind, no
`Option[Option[U]]` nesting) and `filter` (drop a `Some` by predicate).

```nova
module tour.collections_tour

import std.collections.hash_map.{HashMap}
import std.collections.vec_iter

fn main() Io {
    ro xs []int = []int.of(1, 2, 3, 4, 5, 6, 7, 8)
    println("count=${xs.iter().count()} evens=${xs.iter().filter(|x| x % 2 == 0).count()}")

    ro m HashMap[str, int] = ["a": 1, "b": 2, "c": 3]
    ro key = "b"
    ro val = m.get(key)
    println("m.len()=${m.len()} m[b]=${val}")

    ro port = Some(10).flat_map(|x| Some(x * 100)) ?? 8080
    ro none_port = (None as Option[int]).flat_map(|x| Some(x * 100)) ?? 8080
    println("port=${port} none_port=${none_port}")

    ro evens_only = Some(10).filter(|x| x % 2 == 0)
    ro odds_dropped = Some(3).filter(|x| x % 2 == 0)
    println("evens_only=${evens_only} odds_dropped=${odds_dropped}")
}
```

```text
count=8 evens=4
m.len()=3 m[b]=Some(2)
port=1000 none_port=8080
evens_only=Some(10) odds_dropped=None
```

## 7. Errors: Result + `?`, panic

Nova's error-handling rule ([docs/dev/idioms/error-handling.md](../dev/idioms/error-handling.md)):
**panic** is for a broken caller contract (a programmer bug — out-of-bounds
access, a violated `requires`) and is never recoverable; **`Result[T, E]`**
is for recoverable failure with an inspectable cause, and `?` propagates an
`Err` out of the enclosing `Result`-returning function (D85). `Option[T]` is
reserved for genuine absence (`find`, `get`), not fallibility — there is no
`_opt` twin of a fallible operation.

```nova
module tour.errors

type ParseErr enum Empty | BadDigit

fn parse_digit(s str) -> Result[int, ParseErr] {
    if s == "" { return Err(Empty) }
    ro c = s.bytes()[0]
    if c < 48 || c > 57 { return Err(BadDigit) }
    Ok((c as int) - 48)
}

fn parse_two(a str, b str) -> Result[int, ParseErr] {
    ro x = parse_digit(a)?
    ro y = parse_digit(b)?
    Ok(x + y)
}

fn main() Io {
    match parse_two("3", "4") {
        Ok(sum)  => println("sum = ${sum}")
        Err(_e)  => println("parse failed")
    }
    match parse_two("3", "x") {
        Ok(sum) => println("sum = ${sum}")
        Err(_e) => println("parse failed as expected")
    }

    ro xs = []int.of(1, 2, 3)
    if xs.len() > 5 {
        ro _oob = xs[10]  // would panic: out-of-bounds is not reached here
    }
    println("done")
}
```

```text
sum = 7
parse failed as expected
done
```

## 8. Modules: folder = module, imports, nova.toml

A **module** is either a single file `X.nv` or a **folder** `X/` whose
peer files all declare the *same* `module` path and share one namespace —
items in one peer file are visible in another without an import. Every
import path is fully qualified from the **package** root (the directory
with `nova.toml`); a package's own modules are imported the same way an
external package's are — e.g. `std.collections.vec` reaches into the
`std` package from anywhere, including from another module inside `std`
itself.

```nova
module tour.greeter

export type Greeting { text str }

export fn greet(name str) -> Greeting => { text: "Hello, ${name}!" }
```

```nova
module tour.greeter

import std.unicode

export fn shout(g Greeting) -> str => g.text.to_upper()
```

```nova
module tour.modules_tour

import nova_examples.tour.greeter.{greet, shout}

fn main() Io {
    ro g = greet("Nova")
    println(g.text)
    println(shout(g))
}
```

```text
Hello, Nova!
HELLO, NOVA!
```

A minimal `nova.toml` at the package root declares the package name and
version — see [Quickstart](quickstart.md#hello-nova) for the smallest
possible one. Workspaces (`[workspace] members = [...]`) group several
packages in a monorepo, as this repository's own root `nova.toml` does for
`std/`, `examples/`, and `spec_tests/`.

## 9. Effects in types

Network, disk, the clock, randomness, logging, mutation, errors — in Nova
these are all **effects**. A function declares in its signature exactly
which effects *it itself* performs; calling another function does not pull
that function's effects up into the caller's signature (the one exception
is `Fail`, which propagates transitively). Each effect has a **handler**
that intercepts its operations, substituted via `with Handler = effect X
{ ... } { body }` — swap in a deterministic fake for tests without
touching the function under test. This is distinct from `protocol`: an
effect is "how to do something" (swappable implementation), a protocol is
"what a value can do" (fixed per type). Internal modules (`std/**`) and
programs (`examples/**`) build under `--strict-effects`
(`nova build --strict-effects`), an experimental flag that promotes
undeclared-transitive-effect and effect-erasure warnings to hard errors.

```nova
module tour.effects_tour

type Counter effect {
    fn next() -> int
}

fn count_three() Counter -> int {
    ro a = Counter.next()
    ro b = Counter.next()
    ro c = Counter.next()
    a + b + c
}

fn main() Io {
    mut state = 0
    with Counter = effect Counter {
        next() -> int {
            state += 1
            return state
        }
    } {
        ro total = count_three()
        println("total = ${total}")   // 1 + 2 + 3 = 6
    }
}
```

```text
total = 6
```

## 10. Ownership: consume, defer, auto-`@cleanup`

A `consume` binding owns its resource. If the resource requires
explicit consumption, transfer or close it on every exit path.
For a single-name binding `consume r = expr`, the compiler inserts
automatic cleanup if the type declares an effect-free `@cleanup`.
Cleanup runs on exit if the binding still owns the resource.

A `defer { … }` block registers an action for scope exit. The example
prints the messages in reverse registration order.
[Ownership and cleanup rules](../../spec/runtime.md)

```nova
module tour.consume_tour

type Resource consume { id int }

fn Resource consume @cleanup(_outcome ScopeOutcome) -> () {
    ()
}

fn Resource consume @close() -> () { () }

fn make(id int) -> Resource => { id }

fn main() Io {
    {
        defer { println("first defer registered, runs LAST") }
        defer { println("second defer registered, runs FIRST") }
        println("inside scope")
    }
    println("explicit-consume demo below")
}


test "D432: bare consume-let never touched still compiles + runs" {
    consume r = make(1)
    ro id_val = r.id
    assert(id_val == 1)
}


test "explicit consume + close still works (pre-D432 form)" {
    consume r2 = make(2)
    r2.close()
    assert(true)
}
```

`nova build` output (`main` only — `test` blocks run under `nova test`):

```text
inside scope
second defer registered, runs FIRST
first defer registered, runs LAST
explicit-consume demo below
```

`nova test` on the same file: `PASS: 1  FAIL: 0`.

## 11. Concurrency: spawn, parallel for, supervised, channels

A `spawn { … }` block starts a child fiber. The
`supervised { … }` scope waits for its children before it exits.
In this example, `deadline:` sets a shared deadline.
A `parallel for` collects values in completion order. A channel
carries the result from a child to the code waiting for it.
[Basic concurrency examples](structured-concurrency.md)

```nova
module tour.concurrency

import std.time.duration

fn probe(latency_ms int, deadline Monotonic) Time -> str {
    ro { tx, rx } = Channel[bool].new(1)
    mut timed_out = AtomicBool.new(false)
    with Fail[TimeoutError] = |_e| { timed_out.store(true) } {
        supervised(deadline: deadline) {
            spawn {
                latency_ms.to_millis().sleep()
                ro _ = tx.try_send(true)
            }
        }
    }
    if timed_out.load() {
        "cancelled"
    } else {
        match rx.try_recv() {
            Some(_) => "done"
            None    => "cancelled"
        }
    }
}

fn fan_out(latencies []int, deadline Monotonic) Time -> []str {
    ro outcomes = parallel for i int in 0..latencies.len() {
        probe(latencies[i], deadline)
    }
    outcomes
}

fn main() Time Io {
    ro latencies []int = [10, 20, 300]   // ms; last one misses the budget
    ro t0 = Monotonic.now()
    ro deadline = t0 + 60.to_millis()
    ro outcomes = fan_out(latencies, deadline)
    mut done = 0
    mut cancelled = 0
    for i int in 0..outcomes.len() {
        if outcomes[i] == "done" { done += 1 } else { cancelled += 1 }
    }
    println("done=${done} cancelled=${cancelled}")
}
```

```text
done=2 cancelled=1
```

(Timing-dependent in general, but structurally: two sources beat the
60ms budget, the 300ms one is cancelled — not silently discarded after
completing.)

## 12. FFI and unsafe, briefly

Nova's opaque-pointer type is `*()` (pointer to unit — `void*` in C); the
old built-in `ptr` type was removed. Wrap a raw `*()` in a record for a
**typed handle** so distinct native resources (a file handle vs. a socket
handle) aren't interchangeable at compile time, even though both are
`void*` on the C side. `extern "C" fn name(args) -> ret` (D282) declares a
binding to a C symbol; the full cookbook — layered wrapping, tuple-by-value
returns, linking a static/shared library via `[ffi]` in `nova.toml` — is in
[docs/guide/ffi-cookbook.md](ffi-cookbook.md).

```nova
module tour.ffi_tour

type FileHandle { ro value *() }

fn main() Io {
    ro nothing *() = (0 as *())

    ro raw *() = 0x1000 as *()

    ro raw_as_int = raw as int
    ro raw_back *() = raw_as_int as *()
    println("raw == raw_back: ${raw == raw_back}")

    ro handle = FileHandle { value: raw }
    println("handle.value as int = ${handle.value as int}")
    println("nothing as int = ${nothing as int}")

}
```

```text
raw == raw_back: true
handle.value as int = 4096
nothing as int = 0
```

## Where to go next

- [spec/overview.ru.md](../../spec/overview.ru.md) — the central idea (effects),
  the killer use-case, and the supporting design decisions in one page.
- [spec/decisions/](../../spec/decisions/) — the D-numbered decision log,
  the authoritative source for every piece of Nova syntax and semantics;
  every construct in this tour traces back to a decision there.
- [Quickstart](quickstart.md) — install Nova and run your first program.
- [examples/flagship/aggregator](../../examples/flagship/aggregator) — the
  full-sized version of the concurrency example: a real HTTP server, a web
  UI, and the same effect-checked signature under `--strict-effects`.
- [docs/dev/idioms/error-handling.md](../dev/idioms/error-handling.md),
  [docs/guide/channels.md](channels.md), [docs/guide/ffi-cookbook.md](ffi-cookbook.md),
  [docs/guide/cleanup-cookbook.md](cleanup-cookbook.md) — deeper dives on
  errors, channels/`select`, FFI, and consume/cleanup respectively.
- [docs/dev/test-conventions.md](../dev/test-conventions.md) — how `nova test` and
  `EXPECT_*` markers work.
