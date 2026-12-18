**English** | [Русский](structured-concurrency.ru.md)

<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# Structured concurrency: `supervised` scopes, deadlines, cancellation

A `supervised { }` scope owns every fiber spawned inside it: the scope does
not exit until all children finished or were cancelled, and `spawn` is only
legal inside such a scope (D50). This page covers the scope *lifetime*
controls — deadlines (`timeout:` / `deadline:`) and cooperative cancellation
(`cancel:`) — and the one placement rule people get wrong on the first try.

For channels and `select`, see [channels](channels.md). For resource cleanup
on scope exit, see the [cleanup cookbook](cleanup-cookbook.md).

## Waiting and the handler context

Nova has no `await` keyword: the model is not async/await but M:N — many stackful fibers scheduled over fewer OS threads. An ordinary waiting operation, such as `recv()` on an empty channel, parks the current fiber and lets the scheduler run another one on the same thread. An effect operation does not inherently suspend execution; suspension depends on its implementation.

Under [D80](../../spec/decisions/06-concurrency.md#d80-handler-scoping-per-fiber), active handler bindings belong to a fiber. `spawn` inherits a snapshot of the current handler pointers; later `with` bindings are local to the child. The scheduler saves and restores this context when switching fibers. A pointer snapshot does not imply a deep copy of handler state.

```nova
test "two fibers communicate on a single worker without await" {
    runtime.init(1)
    ro { tx: ready_tx, rx: ready_rx } = Channel[int].new(1)
    ro { tx: data_tx, rx: data_rx } = Channel[int].new(1)
    supervised {
        spawn {
            ready_tx.send(1)
            assert((data_rx.recv() ?? -1) == 42)
        }
        spawn {
            assert((ready_rx.recv() ?? -1) == 1)
            data_tx.send(42)
        }
    }
    ready_tx.close()
    data_tx.close()
    runtime.shutdown()
    println("handoff-ok")
}
```

The test prints one line on success.

```text
handoff-ok
```

The example checks channel handoff with assertions rather than relying on console ordering. Run the individual file with `nova test example.nv --jobs 1`.

`runtime.yield()` explicitly gives up execution. [D103](../../spec/decisions/06-concurrency.md#d103-preemption--sysmon-thread--codegen-safepoints) separately defines safepoints for CPU-bound code. Neither mechanism promises to interrupt an arbitrary blocking C/FFI call.

## Deadlines: `timeout:` / `deadline:`

A scope can carry its own deadline — either relative (`timeout:` takes a
`Duration`) or absolute (`deadline:` takes a `Monotonic` instant):

```nova
supervised(timeout: 5.to_seconds()) {
    spawn { work() }
}
```

When the deadline expires, all children are cancelled and the scope **fails
with a typed `TimeoutError`**. This is the "deadline on a scope" school
(Kotlin/Swift/Trio) rather than the Go/Rust "deadline on a descriptor"
school: the deadline is attached to a region of the program, not to each
individual I/O handle inside it.

### Where the handler goes — outside the scope

The deadline belongs to the scope, so its expiry is an **exit** event: by the
time `TimeoutError` flies, the scope — including any handler installed inside
it — is already unwound. The handler must be installed **around** the scope:

```nova
// ✅ WORKING form: handler OUTSIDE supervised(timeout:)
mut timed_out = AtomicBool.new(false)
ro r = with Fail[TimeoutError] = |_e| {
    timed_out.store(true)
    0
} {
    supervised(timeout: 50.to_millis()) {
        spawn { 5000.to_millis().sleep() }
    }
    5                       // reached only when the scope finished in time
}
```

The natural-looking inverse — handler *inside* the scope — compiles, but
catches nothing:

```nova
// ❌ NON-WORKING form: handler INSIDE the scope it is supposed to guard.
// Compiles, but on expiry the program dies with:
//   nova: unhandled Fail: supervised-timeout: scope deadline exceeded
supervised(timeout: 50.to_millis()) {
    with Fail[TimeoutError] = |_e| { println("never reached") } {
        spawn { 5000.to_millis().sleep() }
    }
}
```

The program never reaches `println`. The runtime writes this diagnostic to standard error.

```text
nova: unhandled Fail: supervised-timeout: scope deadline exceeded
```

Both snippets are verified against the real compiler; the second one exits
with code 127 and the message shown above. If you don't need a fallback
value, it is also fine to install no handler and let `TimeoutError`
propagate to your caller.

(The `mut timed_out` flag is an `AtomicBool` deliberately: a `with Fail`
handler runs in the fiber of the failing operation, not the installing
fiber — a bare `mut` flag would be a data race under M:N, D441.)

## Cooperative cancellation: `cancel:`

A scope can also be finished early from outside the deadline machinery — via
a `CancelToken`:

```nova
ro tok = CancelToken.new()
supervised(cancel: tok) {
    spawn { 10.to_millis().sleep(); tok.cancel() }
    spawn { 5000.to_millis().sleep() }
}
assert(tok.is_cancelled())      // distinguish the outcome after the scope
```

Unlike a deadline, **cancellation throws nothing** — there is nothing to
catch, and that is by design: `tok.cancel()` is a *normal* early completion,
not a failure. The scope simply wraps up sooner and control continues on the
next line. To learn *how* the scope ended, ask the token:
`tok.is_cancelled()`.

`cancel:` and `timeout:` compose — the earlier of the two wins. If the token
fires first, no `TimeoutError` is raised; if the deadline fires first, it is.

> **Direct blocking operations in the scope body** (fixed 2026-08-07, two
> honest remainders). `cancel:` / `timeout:` / `deadline:` now correctly wake
> a direct `Time.sleep` in the scope's own body — the scope wraps up on
> time. Two narrow caveats remain open and tracked: (1) the interrupted
> direct operation resumes **without a throw**, so statements between it and
> the end of the block may still execute before the scope exits — the outer
> observer sees correct timing, but don't put must-not-run-after-cancel code
> there; (2) a direct `Channel.recv()` in the body under `cancel:` still
> hangs. Both are avoided by the same structure: put cancellable work in
> `spawn`-children, as in the snippet above.

## Network reads: always under a deadline

Every network read in your program should live under `supervised(timeout:)`:

```nova
fn fetch_head(addr str) Net Time -> Option[str] {
    with Fail[TimeoutError] = |_e| { None } {
        mut out = ""
        supervised(timeout: 5.to_seconds()) {
            consume conn = TcpStream.connect(addr)!!
            out = conn.read_text(1024)!!
            conn.close()
        }
        Some(out)
    }
}
```

This is not a style preference. The everyday scenario "the server sent part
of the reply and closed the connection" otherwise leaves a bare `read()`
stuck **forever** — and there is a known open defect where a *second* read
after partially received data is not woken even by the scope deadline
(tracked in the project registry; root cause in the libuv layer on Windows,
deliberately deferred until the next tag). The scope deadline reliably
interrupts the *first* read — which is exactly what the pattern above
guards. Until the defect is closed, do not build protocol loops that issue
repeated reads on a stream whose peer may half-close mid-reply; prefer
single bounded reads per scope, as above.

## What the compiler catches, and what it does not

Nova rejects the plainest shape of a data race across a fiber boundary. It
does **not** reject every shape, and the boundary between the two is not where
most people guess — so it is written out here rather than left to be
discovered.

Caught. A `mut` binding captured by a `spawn` body directly:

```nova
fn f() -> () {
    mut acc = 0
    spawn { acc = acc + 1 }        // E_CONCURRENT_MUT_CAPTURE
}
```

Also caught when the closure is handed to a function as an argument and that
function spawns it — one hop or two.

**Not** caught. The same closure stored in a local first, then called inside a
`spawn` right beside it:

```nova
fn f() -> () {
    mut acc = 0
    ro g = || { acc = acc + 1 }
    spawn { g() }                  // accepted; the race is real
}
```

That is the asymmetry worth remembering: **more** indirection is caught,
**zero** indirection through a local is not. The check reads the free
variables of the `spawn` body, where `g` is an ordinary `ro` binding, and does
not look inside it. The same blind spot covers a closure reached through a
collection, an `Option`, currying, or two or more `let`-hops, and a call
through a struct field of function type.

What follows from that, and it is the only rule you need:

- **treat the compiler's silence as "not proven", never as "proven safe"** —
  for concurrency specifically; the effect system's own guarantees are not
  affected by this;
- share mutable state through a lock (`consume g = x.lock()`), a channel, or a
  `#share`-safe type, and the question does not arise;
- if a closure touching mutable state must cross into a fiber, hand it over
  **as an argument** rather than parking it in a local first — that path is
  checked.

The typed safety mark is built: the marker effect `Exclusive` (D493). The
compiler infers it into the row of a closure that holds an alias needing
exclusive access, and a fiber boundary admits a functional value only from a
slot whose row forbids the marker — `forbid Exclusive` in the row, or a row
variable bound `[E forbid Exclusive]`. The value may be reached through a
parameter, a field, a local, a pattern or a factory: what is judged is the row
of the slot it is read from. An unproven slot is refused with
`E_FIBER_UNSAFE_CALL`; a marked value passed into a `forbid Exclusive` slot
with `E_FIBER_UNSAFE_ARG`. (The former opt-in switch `NOVA_FIBER_INDIRECT=1`
is gone: it refused every call across the compile-unit boundary.)

## See also

- [channels](channels.md) — `select`, timeout-as-an-arm pattern, `ChanReader.close_after`
- [cleanup cookbook](cleanup-cookbook.md) — `consume{}` exit timeouts on scope unwind
- `std/src/concurrency/supervised_deadline_test.nv` — the authoritative
  executable examples for every `timeout:`/`deadline:`/`cancel:` combination
- Spec: D50 (structured scopes), D349 (deadlines), D441 (handler fiber
  semantics), `spec/decisions/06-concurrency.md`
