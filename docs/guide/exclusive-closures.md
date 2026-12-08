<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Migrating to `Exclusive`: closures at fiber boundaries

**English** | [Русский](exclusive-closures.ru.md)

With `NOVA_EXCLUSIVE=1` the compiler marks every closure that keeps an alias
of mutable state together with the frame that owns it, and refuses to let
that closure cross a fiber boundary. The mark is `Exclusive`, a marker effect
([D493](../../spec/decisions/04-effects.md#d493-маркерные-эффекты-безопасности-в-строках)).
You never write it: the compiler infers it, and the refusal comes where the
closure is passed on. This page is for authors whose code compiled before and
is refused now: what the refusals mean and the three ways to cure each one.

The check is switched off by default at the time of this writing and is
turned on by the `NOVA_EXCLUSIVE=1` environment variable; see
[The switch](#the-switch). Norm: D493 with its amendment of 2026-12-08 and the three supplements to it
of the same day.

For the boundary forms themselves read
[structured concurrency](structured-concurrency.md); for `consume` read
[consume-types](consume-types.md).

## What happens

A fiber boundary is `spawn`, `parallel for` or `detach`. Each connection's
handler of a server runs on its own fiber, so a closure that closes over the
server's mutable state may run at the same moment as the code that owns that
state. Under M:N scheduling two `next_id += 1` are a real data race.

With the switch on, the compiler reads the captures of every closure at its
creation. If the closure captures, by reference, a value of a type without
`#share` that has more than one holder after the closure is made (the frame
goes on using it, or a second closure holds it), the closure gets the marker
`Exclusive`. Nothing is reported at that point:

```nova
fn main() {
    mut next_id = 1
    ro next = || {
        next_id += 1
    }
    next()
}
```

This compiles and runs. `next` is marked, and calling it in the same fiber is
legal: inside one fiber mutable state and closures over it work as before.

The marker travels with the value: through local bindings, a return, a field,
a container, an argument. It is checked in two places only:

* **a contract `forbid Exclusive`** — a parameter, a field or a channel
  element whose fn type forbids the marker does not accept a marked value;
* **a fiber boundary** — a functional value crosses it only from a slot whose
  type forbids the marker explicitly: `forbid Exclusive` in the fn type
  itself, or the bound `[E forbid Exclusive]` of a row variable. A slot
  without the prohibition proves nothing, even when a clean closure lies in
  it.

Everywhere else nothing changes: a synchronous higher-order function (`map`,
`measure`, a call under a lock) accepts a marked closure as before.

## Before and after: the counter in an HTTP handler

This is the shape of a JSON API over an in-memory list: `next_id` and
`items` are locals of the router builder, and the handler registered on the
route closes over both. It is a reduced copy of the `03-json-api` example of
Polaris.

**Before — refused** (remedy one below):

```nova
type ServerRequest value { ro path str }

type Handler[E forbid Exclusive] fn(ServerRequest) E -> int

fn serve(handler Handler) Detach -> () {
    detach {
        ro _ = handler(ServerRequest { path: "/todos" })
    }
}

fn main() Detach -> () {
    mut next_id = 1
    mut items = Vec[int].new()
    serve(fn(_req ServerRequest) -> int {
        ro created = next_id
        next_id += 1
        items.push(created)
        created
    })
}
```

```text
error: [E_FIBER_UNSAFE_ARG] this closure passed to `serve`'s parameter `handler` (row `fn(..) E -> ..`) carries the marker effect `Exclusive`, which that row forbids (`forbid Exclusive`; D493 §3–§4; NOVA_EXCLUSIVE=1). Fix: keep the state out of the fiber — a `#share` type (`Mutex`, `AtomicInt`), `consume`, `spawn consume` — so no marker is inferred.
```

`Handler[E forbid Exclusive]` is the library's carrier: a handler that will
be run later on another fiber may enter it only if it is free of the marker.
The closure increments `next_id` and pushes to `items`, so it is marked, and
the registration line is refused. The code has not become wrong — it was a
race all along, and the compiler used to let it through.

**After — accepted:** the counter and the list move into one `#share` type
under a `Mutex`, and the handler calls its method:

```nova
import std.runtime.sync.{Mutex}

type ServerRequest value { ro path str }

#share
type TodoStore value priv {
    mut lock    Mutex
    mut items   Vec[int]
    mut next_id int
}

fn TodoStore.new() -> TodoStore => { lock: Mutex.new(), items: [], next_id: 1 }

fn TodoStore mut @create() -> int {
    consume g = @lock.lock()
    ro created = @next_id
    @next_id += 1
    @items.push(created)
    created
}

type Handler[E forbid Exclusive] fn(ServerRequest) E -> int

fn serve(handler Handler) Detach -> () {
    detach {
        ro _ = handler(ServerRequest { path: "/todos" })
    }
}

fn main() Detach -> () {
    mut store = TodoStore.new()
    serve(fn(_req ServerRequest) -> int => store.create())
}
```

A `#share` type tells the check that the alias is safe: a closure capturing
`store` gets no marker, and you write nothing at the registration line. Take
the lock once per action: `@create` reads the counter, increments it and
pushes under one take, so two handlers cannot receive the same id.

## Three remedies

Every refusal of `Exclusive` is cured by one of the same three changes.
Which one fits depends on who needs the state afterwards.

**1. Shared state — a `#share` type.** The state stays shared by every fiber,
and synchronization lives inside the type: `Mutex` around a record, or
`AtomicInt` when a counter is all that is shared. This is the before/after
above. A user type gets `#share` only when access to it is really
synchronized; the compiler checks the fields against the white list of D446.

**2. Ownership moves — `consume`.** The fiber that receives the state becomes
its only holder; the frame that moved it cannot touch it any more:

```nova
fn main() {
    mut items = Vec[int].new()
    supervised {
        spawn consume items {
            items.push(1)
            println(items.len())
        }
    }
}
```

`spawn consume` and `detach consume` are described in
[consume-types](consume-types.md) (D503). When the state need not be shared
at all, the simplest cure is to create it inside the boundary: state created
inside `spawn` is free, nothing is captured.

**3. The carrier forbids the marker.** You are the author of a function or a
type that receives a value to be executed later, inside a boundary. Declare
the requirement once, in the slot — the row variable with the bound on the
carrier type, or `forbid Exclusive` in the fn type of a parameter:

```nova
fn serve(handler fn() forbid Exclusive -> ()) Detach -> () {
    detach {
        handler()
    }
}

fn main() Detach -> () {
    serve(|| { println("hello") })
}
```

Then a marked argument is refused where it is passed, at the caller's
registration line, with the name of your parameter in the message.

The requirement is declared once, in the slot, and it protects the
boundary by itself. A function that only forwards the value — calls it in
sequence, outside any fiber boundary — declares nothing: the mark is a
property of the value, not of the row of the function that happens to
call it. A helper between the author of the closure and the boundary
keeps its plain row, exactly as a Rust function calling a `!Send`
closure in sequence needs no `Send` bound.

**Where the prohibition is written.** Five forms, one rule — the
prohibition belongs to the declaration of the slot:

* a concrete row — `forbid` opens the prohibitions, with no comma before
  it: `fn() Net Time forbid Exclusive -> ServerResponse`;
* a row variable — the bound carries the guarantee: `Handler[E forbid
  Exclusive]`. A variable bound as `[E effects]` takes the effects of the
  actual value but not its prohibitions, so it proves nothing against
  `Exclusive` — only `[E forbid Exclusive]` does;
* not at the place of use — `Handler[Net Time]` names the effects of the
  argument; the prohibition is not written inside the type argument
  there, the carrier declares it once;
* not in a named function — its row says what the function does, and
  `fn g() Io forbid Db -> ()` is an error; the prohibition is the
  contract of a slot: a parameter's type, a field, a bound;
* a bare carrier name — with a row variable of the same name in scope,
  `Handler` is read by the carrier's own parameter, and `Handler[Io]` by
  the frame's variable.

## How to read the refusals

One code per cause. Each text names D493 and the `NOVA_EXCLUSIVE=1` switch.

**`E_FIBER_UNSAFE_ARG` — a marked value entered a `forbid Exclusive`
contract.** The argument is refused at the call, on the argument itself. This
is the refusal of the before/after above: the closure holds an alias, the
parameter forbids the marker. The same code reports a value that is *not
proven* clean — it was read from a slot without the prohibition
(`Undecided`), clean or not:

```nova
type ExclUnprovenSlot value {
    task fn() -> ()
}

fn run_later(task fn() forbid Exclusive -> ()) Detach -> () {
    detach {
        task()
    }
}

fn noop() -> () {}

fn main() Detach -> () {
    ro slot = ExclUnprovenSlot { task: noop }
    run_later(slot.task)
}
```

```text
error: [E_FIBER_UNSAFE_ARG] the value of field `task` passed to `run_later`'s parameter `task` (row `fn(..) forbid Exclusive -> ..`) is not proven free of `Exclusive` (`Undecided`): it is read from the field `task` of `ExclUnprovenSlot` (row `fn(..) -> ..`), whose row has no `forbid Exclusive` (D493 §2, amendment of 2026-12-08; NOVA_EXCLUSIVE=1). Fix: add `forbid Exclusive` to the row of that slot.
```

The cure is on the slot, not at the call: `forbid Exclusive` in the field's
fn type.

**`E_FIBER_UNSAFE_CALL` — the boundary itself: the slot proves nothing.** The
value is called, or installed as a handler, inside the body of a boundary,
and it came from a slot without the prohibition: a field, a channel element,
or a parameter with neither `forbid Exclusive` nor a row variable with the
bound. A field:

```nova
type ExclSlot value {
    task fn() -> ()
}

fn drain(bg ExclSlot) {
    ro task = bg.task
    supervised {
        spawn {
            task()
        }
    }
}

fn noop() -> () {}

fn main() {
    drain(ExclSlot { task: noop })
}
```

```text
error: [E_FIBER_UNSAFE_CALL] call to `task` inside a `spawn` body — the value is read from the field `task` of `ExclSlot` (row `fn(..) -> ..`), and that row has no `forbid Exclusive` (D493 §2, amendment of 2026-12-08; NOVA_EXCLUSIVE=1): for a marker effect a slot proves the marker absent only by an explicit prohibition, so the value is `Undecided` here — a plain fn slot may hold a closure whose row carries `Exclusive`. Fix: add `forbid Exclusive` to the row of that slot (or a bound forbidding it to its function); marked values are then refused where they are stored or passed.
```

Add `forbid Exclusive` to the field's fn type, and the same `main` passes:

```nova
type ExclSlot value {
    task fn() forbid Exclusive -> ()
}

fn drain(bg ExclSlot) {
    ro task = bg.task
    supervised {
        spawn {
            task()
        }
    }
}

fn noop() -> () {}

fn main() {
    drain(ExclSlot { task: noop })
}
```

The parameter case is the one a library author meets:

```nova
fn serve(handler fn() -> ()) Detach -> () {
    detach {
        handler()
    }
}

fn main() Detach -> () {
    serve(|| { println("hello") })
}
```

```text
error: [E_FIBER_UNSAFE_CALL] call to parameter `handler` inside a `detach` body — the parameter may carry `Exclusive`: its row does not forbid the marker, and it has no row variable with the bound `[E forbid Exclusive]` (D493 §4, D446; NOVA_EXCLUSIVE=1). Fix: declare the parameter as `fn() forbid Exclusive -> ()`, or give the function a row variable with that bound, so a marked argument is refused where it is passed.
```

The argument here is clean; what is refused is the unproven parameter. The
cure is remedy three: `forbid Exclusive` in the parameter's type (the
accepted code is above), or `[E forbid Exclusive]` on the function. A
parameter that carries the marker itself is refused with the same code.

**No refusal: a helper calls a marked value in sequence.** A named function
that only calls a marked value — sequentially, outside any fiber boundary —
gets no refusal, and its own row carries no marker. There is no
`E_UNDECLARED_MARKER_EFFECT` any more: the mark is a property of the value,
not of the row of each function up the call chain, and nothing is declared
"transitively". This compiles as it is:

```nova
fn run(f fn() -> ()) -> () {
    f()
}

fn main() {
    mut acc = 0
    run(|| { acc += 1 })
    acc += 1
}
```

The value is still marked, and it is still refused where it matters: pass
it to `run_later` above, to a `forbid Exclusive` slot or to a boundary, and
the refusal is `E_FIBER_UNSAFE_ARG` or `E_FIBER_UNSAFE_CALL`. The guarantee
is given by the `forbid Exclusive` of the boundary's slot, not by the rows
of the functions on the way to it. If the value has to cross the boundary,
the cure is at the state, the same three remedies: here `acc` becomes an
`AtomicInt`, no marker is inferred, and nothing is refused anywhere.

## False marks

The analysis reads types and holders, not control flow. It does not know
whether two fibers really overlap in time, so a closure over an alias that is
never in fact used from two fibers at once is marked all the same:

```nova
fn main() {
    mut hits = 0
    ro bump = || { hits += 1 }
    bump()
    bump()
    supervised {
        spawn {
            bump()
        }
    }
}
```

The frame calls `bump` twice and never touches `hits` after the `spawn`, so
the alias is in fact never used from two fibers at once. But the frame does
touch `hits` after the closure is created — two holders — and the closure is
marked:

```text
error: [E_FIBER_UNSAFE_CALL] call to `bump` inside a `spawn` body — the value's row carries the marker effect `Exclusive` (D493 §4, amendment of 2026-12-08; NOVA_EXCLUSIVE=1): it holds an alias that needs exclusive access, and under M:N scheduling this fiber may run concurrently with the frame that owns it. The author does not write the marker: it is inferred where a closure is created over such an alias (D4). Fix: keep the state out of the fiber — a `#share` type (`Mutex`, `AtomicInt`), `consume`, `spawn consume` — so no marker is inferred, or compute the result BEFORE `spawn` and capture it `ro`.
```

This is deliberate (D493, amendment of 2026-12-08, point 3): a false mark on
lawful code is accepted, and the cures are the same three remedies. Here a
counter under `AtomicInt` is the whole fix:

```nova
import std.runtime.sync.{AtomicInt}

fn main() {
    mut hits = AtomicInt.new(0)
    ro bump = || { ro _ = hits.fetch_add(1) }
    bump()
    bump()
    supervised {
        spawn {
            bump()
        }
    }
}
```

## The switch

`NOVA_EXCLUSIVE=1` turns the check on. Without the variable the compiler
behaves exactly as before: every example on this page that is marked
*refused* compiles when the variable is not set. At the time of this writing
the default is off; the switch to on by default is a separate owner's
command, and this page is to be updated with it (plan 279).

```sh
NOVA_EXCLUSIVE=1 nova check src/main.nv
```

## What the guarantee covers

Data races are excluded: a program where two fibers touch one
unsynchronized mutable value cannot be written —
either the type is synchronized inside (`#share`), or the ownership has moved
(`consume`), or the compiler refused.

Logical races (two orders of events, both safe in memory, one wrong in
meaning) and deadlocks are not excluded: Nova is here on a par with Rust, and
no static check closes them for anyone.

The limitation concerns the crossing of a boundary only. Inside one fiber
mutable state and closures over it work as before.
