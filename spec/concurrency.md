# Concurrency

> The English and Russian editions carry equal authority.

## Structured scopes and tokens

Use `spawn` to start a child fiber in the enclosing `supervised` scope.
The scope waits for its registered children before it exits. The entry
point `main` has an implicit scope. [D92](decisions/06-concurrency.md#current-d92)

Here `spawn { … }` starts a child fiber, and `supervised { … }`
waits for it to finish. The program prints `child` before
`scope exited`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_spawn_scope_example.nv -->

```nova
module standalone.spec_spawn_scope_example

fn main() Io -> () {
    supervised {
        spawn {
            println("child")
        }
    }

    println("scope exited")
}
```

### Channels and `select`

`Channel[T].new(capacity)` returns a pair
`(ChanWriter[T], ChanReader[T])`. Capacity must be positive.
`send` transfers ownership of the value and waits for space in a
full buffer. If the channel is closed, `send` returns `false`. `recv()` returns
`Some(value)` for a received value and `None` once the closed buffer
is empty. [D79](decisions/06-concurrency.md#current-d79) → [D91](decisions/06-concurrency.md#current-d91)

In `select`, a `Some(value) = rx` arm is ready when a value is
available. A `None = rx` arm is ready when the channel is closed
and empty. An `_ = rx` arm accepts either result. If no operation
is ready, a default arm `_ => { … }` runs immediately when present.
[D79](decisions/06-concurrency.md#current-d79) → [D94](decisions/06-concurrency.md#current-d94) → [D414](decisions/06-concurrency.md#current-d414)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_channel_example.nv -->

```nova
module standalone.spec_channel_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    println(tx.send(7))
    tx.close()

    select {
        Some(value) = rx => { println(value) }
        None = rx => { println("closed too early") }
    }

    select {
        Some(_) = rx => { println("unexpected value") }
        None = rx => { println("closed") }
    }
}
```

### Detached fibers

Use `detach` for a fiber that the enclosing scope does not join. [D50](decisions/06-concurrency.md#current-d50)

In this example, `spawn { … }` starts work that the scope waits for.
The program prints `spawned work finished` before `scope exited`.
The fiber started with `detach { … }` waits for a signal. After the
scope exits, `main` sends the signal and explicitly waits for a reply.
The detached fiber prints `detached work finished` last. The
signature of `main` declares the `Detach` effect.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_spawn_detach_example.nv -->

```nova
module standalone.spec_spawn_detach_example

fn main() Io Detach -> () {
    ro (start_tx, start_rx) = Channel[int].new(1)
    ro (done_tx, done_rx) = Channel[int].new(1)

    supervised {
        spawn {
            println("spawned work finished")
        }
        detach {
            start_rx.recv()
            println("detached work finished")
            done_tx.send(1)
        }
    }

    println("scope exited")
    start_tx.send(1)
    done_rx.recv()
}
```

### Cancellation tokens

Use `supervised(cancel: tok) { … }` to make the scope externally cancellable.
The caller creates `tok` with `CancelToken.new()` and retains it when the
scope exits. A token can bind to only one live scope at a time. If a
second live scope tries to bind the token, the runtime panics.
[D75](decisions/06-concurrency.md#current-d75)

Use `tok.cancel()` to request cancellation. If the token is unbound,
it retains the request. If the token is already cancelled on entry,
`supervised` immediately returns `Cancelled` and skips the body.
The scope unbinds the token on exit. You can bind it again. Unbinding
preserves the cancellation request. If the scope skips the body, any
ownership transfers inside it are skipped. Existing owners retain
their cleanup obligations.
[D75](decisions/06-concurrency.md#current-d75) and [D188](decisions/03-syntax.md#current-d188).

If the token is cancelled while the body is running, cancellation takes
effect at a suspension point. Repeated requests preserve the first request.
Use `tok.is_cancelled()` to read the flag without suspending.
After `child.cancelled_by(parent)`, cancellation propagates from
`parent` to `child` only in that direction.
[D75](decisions/06-concurrency.md#current-d75) → [D442](decisions/06-concurrency.md#current-d442)

With `cancel:`, a body of type `T` gives the scope type `Outcome[T]`.
Normal completion returns `Completed(value)`. If token cancellation determines
the outcome, the scope returns `Cancelled` after its children and cleanup
finish. [D75](decisions/06-concurrency.md#current-d75) → [D455](decisions/06-concurrency.md#current-d455)

Current implementations use `Finished(value)` and `Aborted` in the
[prelude](../std/src/prelude/concurrency.nv#L144). D455 records that
implementation difference. [Implementation status](decisions/README.md#consolidation-pilot).

The child calls `token.cancel()`. Cancellation interrupts `rx.recv()`
and the scope runs `defer`, which prints `cleanup`. The
`assert(false)` call checks that the body stops at the interrupted
wait. After the scope exits, `token.is_cancelled()` returns `true`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_supervised_cancel_example.nv -->

```nova
module standalone.spec_supervised_cancel_example

fn main() Io -> () {
    ro token = CancelToken.new()
    ro (tx, rx) = Channel[int].new(1)

    supervised(cancel: token) {
        defer { println("cleanup") }
        spawn { token.cancel() }
        rx.recv()
        assert(false)
    }

    tx.close()
    println(token.is_cancelled())
}
```

## Deadlines and scope outcomes

Use `deadline:` with an absolute `Monotonic` time. Use `timeout:` with a
`Duration` to set the deadline relative to `Monotonic.now()`. Specify each
argument at most once. You can combine either form with `cancel:` in either
order. You cannot combine `deadline:` with `timeout:`. The scope
inherits its enclosing deadline and can shorten it. An already expired
deadline requests cancellation immediately.
[D75](decisions/06-concurrency.md#current-d75) → [D408](decisions/06-concurrency.md#current-d408)

If a scope has both a token and a deadline, the first cancellation request
determines the outcome. If the deadline expires first and no `on_timeout:`
handler applies, the scope reports `Fail[TimeoutError]` after cleanup.
A real user failure takes precedence over cancellation. Panic takes
precedence over user failure.
[D408](decisions/06-concurrency.md#current-d408),
[D414](decisions/06-concurrency.md#current-d414),
[D455](decisions/06-concurrency.md#current-d455)

With a deadline and without `cancel:`, the scope has the type of its body.
An `on_timeout:` handler receives `TimeoutError { deadline_ns i64 }` and
returns a value of the body type in place of `Fail[TimeoutError]`.
[D408](decisions/06-concurrency.md#current-d408) → [D449](decisions/06-concurrency.md#current-d449)

With `cancel:` and a deadline, the scope has type `Outcome[T]`, where
`T` is the body type. The `on_timeout:` handler still returns `T`.
When it returns normally, the scope wraps that value as a completed
outcome, just as it wraps the value returned by the body.
[D449](decisions/06-concurrency.md#current-d449) → [D455](decisions/06-concurrency.md#current-d455)

The scope waits for a value from an empty channel. When the deadline
expires, the `on_timeout:` handler returns `0`. The body and the
handler both return `int`, so `value` has type `int`. The program
prints `0`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_supervised_timeout_example.nv -->

```nova
module standalone.spec_supervised_timeout_example

import std.time.duration

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    ro value = supervised(timeout: 20.to_millis(), on_timeout: |_err| { 0 }) {
        rx.recv() ?? -1
    }
    tx.close()
    println(value)
}
```

## Parallel loops

When a `parallel for` body produces a value of type `T`, the loop
collects a `[]T` in completion order. If the body has type `()`,
the loop performs the actions and returns `()`. An escalated failure
interrupts collection under the scope's failure rules.
[D71](decisions/06-concurrency.md#current-d71) → [D414](decisions/06-concurrency.md#current-d414)

The loop squares each number from `1` through `3` and returns
a `[]int`. A regular `for` then sums the squares. The program
prints the result count `3` and the sum `14`, which does not
depend on completion order.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_parallel_for_example.nv -->

```nova
module standalone.spec_parallel_for_example

fn main() Io -> () {
    ro squares = parallel for n in 1..4 {
        n * n
    }

    mut sum = 0
    for value in squares {
        sum += value
    }
    println(squares.len())
    println(sum)
}
```

A value-producing final expression in `supervised` runs after
all children have joined. A final expression of type `()` runs
before the join. This rule also applies to `parallel for`.
[Evaluation order test](../spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv).

Suspending a fiber lets the runtime run other fibers.
[D14](decisions/06-concurrency.md#current-d14)

## Fiber boundaries

The capture check applies at `spawn`, `parallel for`, and `detach`.
Immutable views can cross a fiber boundary for reading. A mutable capture
requires a type that permits safe mutation through aliases. A mutable
scalar alone does not meet that requirement. The compiler must verify
that every mutating operation of a shared mutable type is atomic or
protected. Function effect rows express safety requirements at call
boundaries.
[D415](decisions/06-concurrency.md#current-d415) → [D446](decisions/06-concurrency.md#current-d446) → [D493](decisions/04-effects.md#current-d493)

Oracle currently accepts `#share` as the author's assertion. The
transition to a checked property requires compiler work. [Implementation status](decisions/README.md#consolidation-pilot)

The check examines what closures capture and values that contain
those closures. If a closure captures mutable state without synchronization,
it belongs to one fiber. This rule also applies if the closure crosses
the boundary indirectly, such as through a record field. A handler that
can run in a child fiber follows the same capture restrictions.
[D415](decisions/06-concurrency.md#current-d415) → [D441](decisions/06-concurrency.md#current-d441)

Use `spawn consume` or `detach consume` to transfer tracked ownership to the
child at launch. After the transfer, using the original binding is an
error. The form with `=` also accepts an independent value snapshot. In
that case, the child receives the snapshot at launch and the source remains
available. If a copy gives access to shared mutable state, including
through a field, the compiler rejects that source.
[D415](decisions/06-concurrency.md#current-d415) → [D503](decisions/06-concurrency.md#current-d503)

Here `spawn consume job { … }` transfers ownership of `job` to the
child fiber. The `finish()` method declares a `consume` receiver
and consumes the resource. The program prints `7`. After the
transfer, the original `job` binding is unavailable.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_spawn_consume_example.nv -->

```nova
module standalone.spec_spawn_consume_example

type Job consume { id int }

fn Job consume @finish() Io -> () {
    println(@id)
}

fn main() Io -> () {
    consume job = Job { id: 7 }
    supervised {
        spawn consume job {
            job.finish()
        }
    }
}
```

Scope cleanup follows the [runtime rules](runtime.md). [D188](decisions/03-syntax.md#current-d188) → [D314](decisions/03-syntax.md#current-d314)

## Delivery and cleanup

The direct body of `supervised` runs in the calling fiber. Cancellation
covers that body as well as the registered children.
[D439](decisions/06-concurrency.md#current-d439) → [D442](decisions/06-concurrency.md#current-d442).
[D408](decisions/06-concurrency.md#current-d408) → [D442](decisions/06-concurrency.md#current-d442)

The scope retains the cancellation request until it finishes. If the runtime cancels
queued work before it starts, that work does not run. If a running
operation has a cancellation protocol, the runtime uses that protocol.
If the work cannot be interrupted, the operation waits for completion and
retains the resources the backend still uses. An operation can release the
waiting fiber early if the remaining work owns all resources independently
and the operation discards the late result.
[D442](decisions/06-concurrency.md#current-d442) → [D501](decisions/06-concurrency.md#current-d501)

When cancellation interrupts a wait, each layer completes its own cleanup
and returns according to its contract. The owning frame (the body of
`supervised`, `spawn`, or `detach`) delivers internal `CANCEL` after the call
that entered the wait. Ordinary execution in that frame stops there.
`Cleanup[E]` remains protected. Cancellation does not roll back external
effects. A deadline sets the time of the request. Cleanup and the completion
of uninterruptible work may take longer. If the compiler proves that a
path in a scope with an explicit or inherited deadline cannot be interrupted,
it issues a warning.
[D442](decisions/06-concurrency.md#current-d442),
[D501](decisions/06-concurrency.md#current-d501),
[D188](decisions/03-syntax.md#current-d188)
