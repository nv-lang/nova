---
source_rev: 0d3b6f8a3
source_date: 2026-10-12
---

> **Informative translation; the Russian text is normative.**
>
> Russian original (normative): [effects.ru.md](effects.ru.md)

# Nova — the effect system

## Declaring and handling effects

An effect declares operations. A handler provides their implementation.
Use an effect if the caller must be able to choose the implementation
with `with`. Use a protocol if the operations belong to the value's
type. An effect type declares operation signatures and has no fields.
A handler can capture the state it needs. [D61](decisions/04-effects.md#d61) · [D62](decisions/04-effects.md#d62)

Write the effect list after the parameters and before `->`. In the
example, `read_counter` calls the `Counter` operation directly and
declares `Counter`. The `with` block installs the handler for the body
and the functions called from it. The program prints `42`.
[D28](decisions/04-effects.md#d28) · [D61](decisions/04-effects.md#d61)

```nova
module standalone.effects_handler_example

type Counter effect {
    fn read() -> int
}

fn read_counter() Counter -> int => Counter.read()

fn main() Io -> () {
    ro handler = effect Counter {
        read() -> int => 42
    }
    ro value = with Counter = handler {
        read_counter()
    }
    println(value)
}
```

[Executable example](../spec_tests/conformance/standalone/effects_handler_example.nv).

Declare an effect with `type X effect { … }`. Create a handler with
`effect X { … }`. Give each handler operation an explicit return type
that matches the effect declaration. Parameter types can be inferred
from the declaration. If the effect has one operation, you can use
a lambda as the handler. [D31](decisions/04-effects.md#d31) ·
[D61](decisions/04-effects.md#d61) · [D142](decisions/02-types.md#d142) ·
[D434](decisions/04-effects.md#d434)

The effect name identifies an effect in a function signature. Qualify an
operation with that name to call it through the active handler. In a
value expression, the effect name denotes the active handler.
[D61](decisions/04-effects.md#d61)

## Standard effects

| Effect | What it describes |
|---|---|
| `Fail[E]` | Contract for catching and handling an error of type E |
| `Io` | stdin/stdout/stderr |
| `Fs` | File system |
| `Net` | Network requests |
| `Db` | Database |
| `Time` | Clock, timers, delays |
| `Random` | RNG |
| `Log` | Structured logging |
| `Trace` | Distributed tracing |
| `Ask[T]` | Reading from context (like Reader) |
| `Alloc[R]` | Allocation in region R |
| `Detach` | A fire-and-forget task outliving the caller ([D50](decisions/06-concurrency.md#d50)) |

`Async`, `Mut`, `Par` are **not** in the standard set per
[D62](decisions/04-effects.md#d62): `Async` — ambient capability
(not part of the type system), `Mut` — replaced by specialized
effects, `Par` — the runtime keyword `parallel for` / `spawn`.

Use `#blocking fn` for a blocking function. [D50](decisions/06-concurrency.md#current-d50).

## Effects in function types

A slot for a function value lists the required minimum effects. A value
can fill that slot if it declares every effect the slot requires and
the rest of the signature is compatible. An empty effect list on the
slot accepts any effect list. Storing or passing the function preserves
its effect obligations. The checker applies those obligations at the
call. Use `forbid` to restrict which effects may run in a block.
[D448](decisions/04-effects.md) · [D63](decisions/04-effects.md#d63)

## Declaring direct and transitive effects

If an exported function calls an effect operation directly, declare
that effect in its signature. For a private function, the compiler can
infer direct effects from the body. The compiler counts the effects of
an inserted `@cleanup` call as direct effects of the function that
owns the resource. If the cleanup can fail, the signature must account
for the corresponding `Fail[E]`.
[D28](decisions/04-effects.md#d28) · [D62](decisions/04-effects.md#d62) ·
[D432](decisions/02-types.md#d432)

If a function calls another function whose effects are unhandled, check
the caller's effect list. By default, an undeclared ordinary transitive
effect produces a warning. You can suppress it with `#allow_transit`
or with `transit_effects = "off"` in `nova.toml`. In
`--strict-effects` mode, an undeclared transitive effect produces
`E_UNDECLARED_TRANSITIVE_EFFECT`. This check also applies to private
functions. The mode still applies the minimum rule for function slots.
[D28](decisions/04-effects.md#d28) · [D62](decisions/04-effects.md#d62) ·
[D448](decisions/04-effects.md)

If an unhandled typed failure can escape a function, its effect list
must account for `Fail[E]`. The same requirement applies to a
transitive failure. The compiler can infer the effect in a private
function. An unhandled transitive marker effect must also be declared.
The suppression settings for ordinary transitive effects do not apply
to marker effects.
[D62](decisions/04-effects.md#d62) · [D85](decisions/04-effects.md#d85) ·
[D493](decisions/04-effects.md#current-d493)

## Async — invisible infrastructure (D62)

Suspension in Nova is **not an effect** but ambient runtime infrastructure.
**No `Future<T>` in the type.** No `await`. There is no function color.
The programmer does not see "can this function suspend" in its signature.

```nova
fn fetch(url str) Net -> Response => ...
fn handler(req Request) Net Db -> Response {
    ro user = fetch_user(req.id)        // никаких .await
    ro posts = fetch_posts(user.id)
    Response.json(posts)
}
```

Under the hood — a fiber-based scheduler (like Go/OCaml 5). The cost —
kilobytes of memory per fiber; a million fibers per machine — normal.

If you need the guarantee "no suspension allowed here" — use the
[`realtime { ... }`](decisions/04-effects.md#d64) block as an
inverse marker.

Details — [decisions/06-concurrency.md#d14](decisions/06-concurrency.md#d14),
[decisions/04-effects.md#d62](decisions/04-effects.md#d62).

## Default handler without `with` ([D431](decisions/04-effects.md#d431))

Some effects (`Time` — the canonical example) work **without an explicit
`with`**, if the programmer did not install their own handler:

```nova
fn log_uptime() Time Io -> () =>
    println("${Time.now()}")   // handler не установлен — используется дефолтный (real-clock)
```

This is not "an effect without a handler" — the compiler synthesizes a
**lazy, once-per-thread** default constructor via the
`#default_handler(EffectName)` attribute on an ordinary handler-literal
factory in `.nv` source (not a hardcode in Rust). `with Effect = ...`
still fully overrides the default — the mechanism does not lose
mockability, it just removes the need to write `with` for the typical
bootstrap case.

## What is NOT an effect — Panic

Not every interruption is an effect. **Hardware/mathematical faults**
are not stated in the signature:

- Division by zero
- Integer overflow
- Out-of-bounds array access
- Stack overflow
- Out-of-memory

They form the `Panic` category. The programmer does **not catch panic in
code** — it is the death of the current fiber, the runtime handles it at
the boundary:

```nova
import std.concurrency.supervisor as sup

fn handle_request(id int) -> int =>
    id / id                // если panic (напр. id == 0 → div/0) — fiber умирает

fn server(ids []int) -> () =>
    with Supervisor = sup.stop() {           // упавший ребёнок НЕ отменяет siblings
        supervised {
            for id in ids { spawn { handle_request(id) } }
        }
    }
```

**The outcome of cancellation is visible in the VALUE of the scope** ([D455](decisions/06-concurrency.md#d455)):
a scope with `cancel:` returns not `T` but `Outcome[T]` = `Done(T) | Cancelled`, and the caller
takes the outcome apart with `match`. Without `cancel:` the type is as before — only the one
who ordered cancellation pays. The reason: cancellation throws nothing, and without an outcome
in the value "the scope finished" and "the scope was cancelled" are indistinguishable — so a
correct completion has nothing to check.

The supervision strategy is an ordinary **effect-handler** (`Supervisor`,
[D416](decisions/06-concurrency.md#d416)), not a named parameter:
ready-made policies — `sup.stop()` (the failed one is "dropped", the others
continue, its error is not lost — retained) and `sup.escalate()` (equivalent
to the default: the error becomes primary, siblings are cancelled
cooperatively). A custom policy — an ordinary handler literal:
`on_child_fail(idx int, err any) -> Decision`,
where `Decision` is `Escalate` or `Stop`. **The `Restart` family is absent
from the vocabulary** (retracted 2026-07-10) — the restart idiom is foreign
to structured concurrency for fibers; retry lives inside the child's body
(`std.concurrency.retry`), not in the supervisor.

`panic` is the death of a **fiber**, not the process. In a server only the
current request falls, everything else keeps working. If you need to
guaranteed-kill the process — a separate `exit(code, msg)` function ([D13](decisions/08-runtime.md#d13)).

Otherwise `Fail[DivByZero]` would be in every other signature — the
informativeness of effects would disappear. A conscious compromise,
in detail — [decisions/08-runtime.md#d13](decisions/08-runtime.md#d13).

## What a failure prints ([D462](decisions/08-runtime.md#d462))

An unhandled failure — a `Fail` nobody caught, a `panic`, a typed `Fail` — is
ONE record: the kind, the message, the throw site, the `?`-propagation chain
that carried it, and any cleanup errors it suppressed. Whoever RUNS the program
picks the shape; whoever built it does not have to decide in advance:

```
$ ./app                              # nobody is parsing — a person reads it
nova: unhandled Fail: leaf-error
  at app.nv:29 (throw site)
  propagation trace (`?`-chain, oldest first):
    via app.nv:19 (?)

$ NOVA_PANIC_FORMAT=json ./app       # a tool is parsing — one line, stable keys
{"nova_failure":1,"kind":"fail","message":"leaf-error",
 "site":{"file":"app.nv","line":29},"trace":[{"file":"app.nv","line":19}],
 "trace_dropped":0,"suppressed":[]}
```

Human output is the default: a tool asks for the machine format explicitly, a
person should never have to read JSON without asking. An environment variable
rather than a build flag — rebuilding a program to get a machine-readable log
would be absurd.

### Reading a failure from code ([D463](decisions/08-runtime.md#d463))

The same record the runtime prints is available to the program that handles the
failure -- three free accessors, no new types and no new keyword:

```nova
with Supervisor = effect Supervisor {
    on_child_fail(idx, err) -> Decision {
        Log.error(report())                                  // the whole record
        for s in suppressed() { Log.warn(s) }                // cleanup failures
        if Some(c) = cause() { Log.error("caused by: ", c) } // one step back
        return if err is Panic { Decision.Stop } else { Decision.Restart }
    }
}
```

`report()` renders through the SAME renderer that prints a terminal failure, so
`NOVA_PANIC_FORMAT` governs both -- there is no second format to drift. `cause()`
is one optional step back, the shape Rust spells `source()`, Java `getCause()` and
Go `errors.Unwrap`; walk it to get a chain. `suppressed()` is the D158 pocket and
does not change.

A handler that throws INSTEAD of the error it caught binds that error as the cause
automatically -- Nova needs no `from`, because the place where the replacement
happens is exactly the handler arm, where the caught error is the parameter.
A cleanup that throws BESIDE a still-propagating error goes to `suppressed()`
instead. The split is structural, not a heuristic.

## Cross-fiber safety — a property of the type, a requirement at the boundary (D446)

The rule in one sentence: **a value may be reachable from more than one fiber
only if it is immutable, or solely owned by one owner, or its type is declared
safe for concurrent use — and that declaration is checked by the compiler.**

It is checked in three local steps, without reachability analysis:

- a type carries a checkable "safe for concurrent use" property;
- a closure is safe when everything it captured is safe;
- a function that accepts a value which will LATER run concurrently
  (installing middleware, registering a handler) declares that requirement in
  its own signature.

The compiler does not work out who calls from where: every entry into
concurrency demands the property from what it accepts. Details and rationale —
[D446](decisions/06-concurrency.md#d446).

How the compiler judges it today (D446, amendment 2026-09-30): EVERY function
and method gets a "safe" tag; what is not proven is unsafe
(`E_FIBER_UNSAFE_CALL` on a call inside `spawn`/`detach`/`parallel for`, with
the chain to the cause); the tag rests on no shared mutable state, a live lock,
or a checked safe type. **Named limit:** an indirect call (a closure held in a
 local, a parameter or a field) is not judged by default yet — registry #866;
 the accepted specification direction is recorded in
 [D493](decisions/04-effects.md#d493-маркерные-эффекты-безопасности-в-строках),
 not a claim about current implementation: its marker set remains empty until a
 separate stage, and this decision does not implement stages E1–E3. D493 makes
 `forbid` in an effect row a guarantee only for marker effects; for capabilities
 it is a documentary contract, while actual protection remains
 `forbid X { body }` under D63. The specified `Exclusive` marker belongs in a
 closure function type when capture aliases require exclusive access; an
 undecided analysis is rejected (fail-closed).

## Roles — `throw` / `Fail[E]` / handler

To avoid confusing the layers, three participants in error handling:

- **`throw err`** — language syntax, raises an error. After `throw`
  control never returns to that point (the operation type is `never`).
- **`Fail[E]`** — the effect contract for catching and handling an error.
- **a `Fail[E]` handler** — what catches the error. A handler has
  exactly two outcomes:
  - complete the `with`-block with a value via `interrupt v`,
  - rethrow the error further via `throw`.

  Resuming the call at the `throw` point is impossible — the operation
  type is `never`, there is nothing to return to that point.

## The `?` and `!!` operators

The programmer chooses the handling style at the usage site
([D85](decisions/04-effects.md#d85)):

- **`expr?`** — return-style: "didn't work — wrap it upward as a
  value". The enclosing function must return `Option`/`Result`.
- **`expr!!`** — throw-style: "didn't work — throw via `Fail`".
  The enclosing function must have `Fail[E]` in its signature.

```nova
fn pipeline_return(s str) -> Result[int, ParseError] {
    ro n = parse(s)?            // на Err: return Err(e)
    validate(n)?
    Ok(n)
}

fn pipeline_throw(s str) Fail[ParseError] -> int {
    ro n = parse(s)!!           // на Err: throw e
    validate(n)!!
    n
}
```

Both operators work for `Option[T]` and `Result[T, E]` alike. For
`Option!!`, `RuntimeNoneError` is thrown (a prelude unit type). The twin
methods `.unwrap()` / `.unwrap_or(v)` / `.unwrap_or_else(f)` were
**retracted** (2026-07-07) — the only canonical path is the operator one
(`!!`, `??`); there are no methods on `Option`/`Result` with the same
meaning in the prelude.

**Enforcement at the export boundary ([№113](decisions/04-effects.md#d85),
2026-07-25).** `expr!!` in an `export fn` whose signature carries no
compatible `Fail[E]` (and the throw is not caught by a local
`with Fail = ... {}`) — compile error `E_BANG_REQUIRES_FAIL`. For
**private** functions this does not apply — D28 auto-inference works there
(see above): `Fail` is silently inserted into the effect row if the body
uses `throw`/`!!`. If `!!` guards a program invariant rather than real
fallibility (typical example — a setter over a compile-time-known literal),
the way out is `?? panic("...")` instead of dragging `Fail` into the public
signature.

In parallel, **`??`** remains — coalesce / custom fallback:

```nova
ro port = config.get("port") ?? 8080                   // default
ro port = config.get("port") ?? throw MyError          // custom throw
ro port = config.get("port") ?? panic("no port")       // panic (D13)
```

The **`?? return ...`** form (early exit from the enclosing function) depends
on whether the function has a wrapper to propagate
([D86](decisions/04-effects.md#d86) amend 2026-07-23 + amend 2026-09-01):

* the function returns `Option`/`Result` — the form is **refused**
  (`E_COALESCE_RETURN_FALLBACK`): it would be a second door to `?`. The canon
  is `X?` (the same wrapper outward), `.ok()?` (Result → the function returns
  Option), `.map_err(...)?` (the error type changes), `.ok_or(err)?`
  (Option → the function returns Result);
* the function returns anything else (`bool`, a number, `()`, a tuple, a type
  of your own) — the form is **legal**: there is nothing to propagate, `?`
  does not apply, and its alternative is a two-arm `match` (also legal);
* in a generic function, when the operand's or the return's type mentions a
  type parameter — the form is **refused** (`T` may be instantiated with
  `Option`, and the form would again be a second door to `?`).

```nova
fn is_big(x int) -> bool {
    ro v = lookup(x) ?? return false   // legal: `-> bool`, no wrapper
    v > 10
}
```

The early exit is a real `return`: `defer`, `errdefer` and `ensures`
contracts all run. An `Err(e)` is discarded, as with ordinary `??`; if you
need `e` inside, write a `match`. Under a generic parameter the form is
refused — `T` may arrive as `Option`.

## Alternative: explicit Result

```nova
fn parse(s str) -> Result[int, ParseError] => ...
```

Two styles of the same thing. `Fail` — sugar over `Result`.
The default for application code is `Fail` (more readable); for libraries
with an important error type — explicit `Result`.

## What an effect operation looks like ([D456](decisions/04-effects.md#d456))

An effect operation is an ordinary Nova function with exactly one element taken away:
the receiver `@`, because an effect has no instance. Everything else the language can
do is available to it and expected of it — generics, `Result`/`Option`, records and
sums, collections, function parameters, named types instead of bare numbers.

The converse is a rule too: at an effect boundary there is no negative `errno` in
place of an error, no empty string as the sign of "none", no traversal by index
(`_len` + `_at`), no out-parameters, no raw `int` handles, no counters beside the
data, and no `str` holding non-UTF-8 bytes. C forms live in the `extern "C"` layer
`ffi.nv` and inside the `real_*` handler: **the handler is a translator, not a
pass-through channel.**

The reason is not beauty. The effect boundary is exactly what the author of a mock
sees, and substitutability is what we call the language's distinction: if a C form is
visible in the declaration, the translation simply has not been written, and everyone
who writes a test will have to write it.

**One exception, and the owner's decision of 2026-08-12 made it a named refusal rather
than a silent failure:** generics in effects are NOT supported on either axis of
generalisation — neither on the operation (`type Wrap effect { around[T](body
fn fn() -> T) -> T }`, registry 221.1 #570) nor on the effect itself (`type Store[T]
effect { ... }`, registry 221.1 #614). Before that decision both forms passed
`nova check` green and failed only in the C compiler (`Nova_T*`/`unknown type
name 'NovaVtable_Store'`) — now the checker rejects both with a named error
(`E_EFFECT_OP_GENERIC_UNSUPPORTED` / `E_EFFECT_GENERIC_UNSUPPORTED`) right at the
declaration. Rank-2 polymorphism through a vtable slot with a single signature is open
question Q6; only the retracted bootstrap interpreter ever supported it. The compiler
intrinsic `Fail[E]` is the exception to the refusal: it is the sugar target of
`throw`/`!!` with its own runtime machinery, not a user effect through the common
vtable path. For comparison: a generic PROTOCOL works both as a bound and directly as
a type (a box with a vtable) — verified by build and run. So the matter is not
generics as such, but the effect's vtable.

## The main point

Effects are a **promise in the signature** + a **catch point**. One
mechanism for what other languages spread across `try/catch`,
`async/await`, dependency injection, mocks, and `unsafe`.
