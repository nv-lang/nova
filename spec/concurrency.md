# Concurrency

> The English and Russian editions carry equal authority.

## Structured scopes and tokens

Use `spawn` to start a child fiber in the enclosing `supervised` scope.
The scope waits for its registered children before it exits. The entry
point `main` has an implicit scope. [D92](decisions/06-concurrency.md#current-d92)

Use `detach` for a fiber that the enclosing scope does not join. [D50](decisions/06-concurrency.md#current-d50)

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

When cancellation interrupts a wait in the fiber that owns the scope,
the called layer finishes its cleanup protocol and returns according to
its contract. The owning block stops after that call and delivers the
pending `CANCEL` at its suspension boundary. If the waiting fiber is a
child of the cancelled scope and cancellation is unmasked, the wait
throws `CANCEL` with the scope's reason. With cancellation masked, cleanup
continues and delivery remains pending. `Cleanup[E]` remains protected.

A deadline sets the time of the request. Cleanup and uninterruptible work
may take longer. If the compiler proves that a path under an explicit or
inherited deadline cannot be interrupted, it issues a warning. A timed
scope's deadline still governs waits registered after it expired, including
waits in nested scopes. An operation that completed before cancellation
retains its result. Cancellation leaves completed external effects intact.
[D442](decisions/06-concurrency.md#current-d442),
[D501](decisions/06-concurrency.md#current-d501),
[D188](decisions/03-syntax.md#current-d188)

If cancellation interrupts a `Barrier.wait_with_action` action, the
round becomes broken. If cancellation interrupts the initializer of a
`Once`, `OnceCell`, or `Lazy`, initialization fails. `Once` becomes
`Poisoned`. `OnceCell` and `Lazy` leave the cell empty and rethrow
`CANCEL`.
[Coordination and single-initialization primitives](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/06-concurrency.md).

## Fiber boundaries

The capture check applies at `spawn`, `parallel for`, and `detach`.
Immutable views can cross a fiber boundary for reading. A mutable capture
requires a type that permits safe mutation through aliases. A mutable
scalar alone does not meet that requirement. The compiler must verify
that every mutating operation of a shared mutable type is atomic or
protected. Function effect rows express safety requirements at call
boundaries. For a function value, the compiler derives the marker
`Exclusive` from the closure's captures when the closure is created.
The value crosses the boundary only from a slot whose row explicitly
forbids the marker; a slot without that `forbid` does not prove the
value safe, and the checker rejects it. The slot must forbid every
marker effect, not only some of them. A closure gets its marker from
the compiler; a named function that only calls a marked value in
sequence does not declare it and gets no error.
[D415](decisions/06-concurrency.md#current-d415) → [D446](decisions/06-concurrency.md#current-d446) → [D493](decisions/04-effects.md#current-d493)

A function value is judged by the row of the slot it is read from, including a
value reached through a parameter, a field, a local, a pattern or a factory.
The same check applies to indirect calls.
[D446](decisions/06-concurrency.md#current-d446)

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

Scope cleanup follows the [runtime rules](runtime.md). [D188](decisions/03-syntax.md#current-d188) → [D314](decisions/03-syntax.md#current-d314)

## Mutex lock isolation

For a user-defined `#share` type, the compiler checks protection of
shared mutable state along every access path, including methods exposed
through protocols. The following rules for lock-protected fields apply
to `Mutex`.

A protected field belongs to the lock of a particular object instance.
The association is inferred only when the same receiver has exactly one
mutex field declared `ro`. Otherwise, each protected field needs an explicit
association with an immutable lock field of that receiver. Initialization and replacement must leave no
accessible external mutable alias to the protected state.

`mutex.with_lock(|| …)` provides protection while the callback runs.
`consume g = mutex.lock()` provides protection for the lifetime of the
owned guard. Every use of state or a view derived from it requires the
corresponding guard to be live on every reachable path. Branches, early
unlock, ownership transfer, failure and cancellation affect that lifetime.

A condition-variable wait ends the lifetime of existing views guarded by
the `Mutex` it temporarily releases. Reacquiring that mutex allows fresh
projections. Other locks keep their protection. Checked call contracts carry
this change across calls and module interfaces.

Checked call contracts preserve borrowing, retention, ownership transfer,
and result provenance across functions, generic code, protocols, function
values and module interfaces.

Use `#guarded_by(lock_field)` before a field to declare its lock.
`#borrow` limits an argument's aliases to the call on every outcome.
`#transfer` requires detached ownership and consumes the argument.
Named transfer parameters also spell `consume`. In a function type, the
parameter attribute precedes its unnamed type. A result written
`-> #isolated T` guarantees detached ownership on success.
A protocol literal uses its existing parameter syntax and inherits
consumption from its resolved `#transfer consume` slot. The compiler checks
the body, ABI and cleanup by the rules for a named implementation.

A protected value can leave the lock as an
independent copy, a value proven safe to share, or an ownership transfer
that leaves valid replacement state before unlock. Copying a handle that
retains a mutable alias does not create an independent copy. Ordinary value
copies follow D32. A shallow wrapper copy can still hold the old mutable
graph after a field is replaced in the original wrapper. A copied mutex
handle gives no proof that the wrappers share one protected location.
An independent clone follows D230 and its checked implementation contract.
In 0.1.15, a `Chan[T]` send arm copies like `ChanTx.send` and can retain
the argument's aliases after the call. The same checked retention effect
applies on the ready and parked paths. A protected view that retention could
carry past its guard is rejected. An independent copy made under the guard
can be sent.
[D446](decisions/06-concurrency.md#current-d446)

## Parallel loops

When a `parallel for` body produces a value of type `T`, the loop
collects a `[]T` in completion order. If the body has type `()`,
the loop performs the actions and returns `()`. An escalated failure
interrupts collection under the scope's failure rules.
[D71](decisions/06-concurrency.md#current-d71) → [D414](decisions/06-concurrency.md#current-d414)

## Scope completion

The entire body of `supervised` runs before the scope joins its
children. This includes the final statement or expression, the contents
of a final block, and the selected arm of a final `if` or `match`. The
scope returns the value already computed when the join succeeds. To use
a result after a child has joined, spawn that child in a nested scope
and read the result after the nested scope completes.
[D414](decisions/06-concurrency.md#current-d414) ·
[Evaluation order test](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv).

If the scope is cancelled, times out, or detects a child's failure during
the join, the outcome takes precedence over the computed value. If the
value still owns a resource, the scope releases it exactly once through
`@cleanup` before delivering the outcome to the caller. If the join
succeeds and the scope completes normally, ownership passes to the caller.
[D188](decisions/03-syntax.md#current-d188) ·
[D414](decisions/06-concurrency.md#current-d414) ·
[Timeout and success test](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/supervised_tail_consume_release.nv) ·
[Child failure test](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/supervised_tail_consume_release_child_fail.nv).

Suspending a fiber lets the runtime run other fibers.
[D14](decisions/06-concurrency.md#current-d14)

## Channels and `select`

`Channel[T].new(capacity)` returns a pair
`(ChanWriter[T], ChanReader[T])`. `Chan[T].new(capacity)` from
`std.concurrency.nvchan` returns a pair with fields `.tx` and `.rx`.
Both constructors require positive capacity.
`send` transfers ownership of the value and waits for space in a
full buffer. If the channel is closed, `send` returns `false`. `recv()` returns
`Some(value)` for a received value and `None` once the closed buffer
is empty. An operation that completed before a cancel was observed
returns its result: `recv` hands over a value that was already copied in,
`send` returns `true` once the receiver has taken the value, and in
`select` only a fired arm outranks the cancel.
[D508](decisions/06-concurrency.md#current-d508) [D79](decisions/06-concurrency.md#current-d79) → [D91](decisions/06-concurrency.md#current-d91)

A `select` uses one endpoint family. A receive arm accepts the built-in
`ChanReader[T]` or the `ChanRx[T]` declared by `std.concurrency.nvchan`;
a send arm accepts the built-in `ChanWriter[T]` or that module's
`ChanTx[T]`. All non-default arms use the same family. Resolve aliases
to the endpoint declaration before choosing the family. A foreign type
with the same name does not qualify. The element type may remain a type
parameter when the endpoint declaration is known.
[D94](decisions/06-concurrency.md#current-d94)

In `select`, a `Some(value) = rx` arm is ready when a value is
available. A `None = rx` arm is ready when the channel is closed
and empty. An `_ = rx` arm accepts either result. If no operation
is ready, a default arm `_ => { … }` runs immediately when present.
[D79](decisions/06-concurrency.md#current-d79) → [D94](decisions/06-concurrency.md#current-d94) → [D414](decisions/06-concurrency.md#current-d414)

The deprecation plan is recorded in [D510](decisions/06-concurrency.md#current-d510).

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

## Parking and waking a fiber

`std.runtime.sync.fiber_park_until(pred, timeout)` suspends the
current fiber until `pred()` returns `true`, the timeout elapses, or
the enclosing scope is cancelled. The timeout has type
`Option[Duration]`. Pass `None` to wait without a deadline. The
example predicate stays false, so the program prints `timed out`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_fiber_park_example.nv -->

```nova
module standalone.spec_fiber_park_example

import std.runtime.sync.{ParkOutcome, fiber_park_until}
import std.time.duration

fn main() Io -> () {
    match fiber_park_until(|| false, Some(10.to_millis())) {
        ParkOutcome.ParkTimedOut => { println("timed out") }
        ParkOutcome.ParkWoken => { assert(false) }
    }
}
```

Readiness returns `ParkWoken`, and a deadline returns `ParkTimedOut`.
Scope cancellation interrupts the park.
`fiber_wake_token() -> WakeToken` returns the current fiber's token.
`fiber_wake(t WakeToken) -> ()` wakes the fiber named by the token and
does nothing when there is no park pending. A wake between the
readiness check and parking is retained. The fiber rechecks the
predicate after waking.
The caller synchronizes use of the token and ensures the fiber is
still alive and registered.

`AtomicIntCell` and `AtomicBoolCell` provide shared atomic state by
reference. The underlying atomics retain their copying restrictions.
[D93](decisions/06-concurrency.md#current-d93) ·
[D447](decisions/02-types.md#current-d447)
