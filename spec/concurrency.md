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

**Process signals (D92, 0.1.19).** By default Nova preserves OS dispositions for SIGINT and SIGTERM. On Linux with Boehm the first successful `AppEvents.shutdown_token()` activates delivery for the rest of the process, even when called by a library. Imports and queries do not activate it. Each signal switches separately during installation. Cancellation or collection of the last token never restores the old handlers. Set `shutdown = "managed"` in the root `[runtime]` section for delivery before main.

**Shutdown tokens (D75/D92, 0.1.19).** Each
`AppEvents.shutdown_token()?` returns a fresh token on Linux with
Boehm GC. Other configurations return Unsupported. `token.wait()` waits for
a request without binding a scope. Local cancellation affects only this
token and its dependents. A signal sets the string reason SIGINT or SIGTERM
unless another request won. Only `AppEvents.shutdown_reason()` identifies
the process signal. Keep the drain token separate from forced cancellation.

Tasks call `AppEvents.wait_shutdown_request()` directly. Before activation it returns Unsupported.
Cancellation removes only that wait. The first reason remains available to late waiters and via `AppEvents.shutdown_reason()`. This query returns None before the first request or outside active delivery. Repeated signals do not cancel work.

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

A child runs its own matching `Fail` handler locally. If a user error escapes
the child, the scope records it for the supervisor. A stopped error does
not reach the outer handler. After joining the children, selecting the
primary error and completing required cleanup, the scope owner delivers
the primary user error once to the matching outer `Fail` handler in the
owner's fiber. The error retains its type, payload and suppressed errors.
This rule applies at each nested scope. Panic and cancellation keep their
own propagation rules.
[D414](decisions/06-concurrency.md#current-d414)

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

From 0.1.17, an unmasked wait interrupted by structural cancellation throws
`CANCEL` with the scope's reason for both the owner and its children. Once
the operation finishes safely, unwinding skips ordinary code after the wait
in every called layer. Each layer runs its protected cleanup exactly once.
A mask defers delivery until the next unmasked suspension point.

Cancellation does not roll back external
effects. A deadline sets the time of the request. Cleanup and the completion
of uninterruptible work may take longer. If the compiler proves that a
path in a scope with an explicit or inherited deadline cannot be interrupted,
it issues a warning.

[D442](decisions/06-concurrency.md#current-d442),
[D501](decisions/06-concurrency.md#current-d501),
[D188](decisions/03-syntax.md#current-d188)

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
There is no separate opt-in mode for indirect calls: the former switch
`NOVA_FIBER_INDIRECT` and its diagnostic `E_FIBER_INDIRECT_CALL` are gone.
[D446](decisions/06-concurrency.md#current-d446)

The send-arm syntax is described in [D94](decisions/06-concurrency.md#current-d94).

Oracle currently accepts `#share` as the author's assertion. The
transition to a checked property requires compiler work. [Implementation status](decisions/README.md#consolidation-pilot)

The check examines what closures capture and values that contain
those closures. If a closure captures mutable state without synchronization,
it belongs to one fiber. This rule also applies if the closure crosses
the boundary indirectly, such as through a record field. A handler that
can run in a child fiber follows the same capture restrictions.
This restriction includes an outer `Fail` handler that runs after the join.
[D415](decisions/06-concurrency.md#current-d415) → [D441](decisions/06-concurrency.md#current-d441)

Use `spawn consume` or `detach consume` to transfer tracked ownership to the
child at launch. After the transfer, using the original binding is an
error. The form with `=` also accepts an independent value snapshot. In
that case, the child receives the snapshot at launch and the source remains
available. Without `=`, only the named independent binding moves.
For other objects the compiler must prove isolation of all reachable mutable
data within the function. The parent permanently loses all related bindings.
An unknown escape prevents transfer. A list moves as a unit and cannot repeat
a mutable group. Right-hand names and operands are checked in the outer scope.
The object is never copied. A reference cannot outlive the parent frame.
[D415](decisions/06-concurrency.md#current-d415) → [D503](decisions/06-concurrency.md#current-d503)

Scope cleanup follows the [runtime rules](runtime.md). [D188](decisions/03-syntax.md#current-d188) → [D314](decisions/03-syntax.md#current-d314)

## Mutex lock isolation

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

From 0.1.15 on, the whole body of `supervised`, including the final
expression, is evaluated before the children are joined; the scope then
waits for the children and returns the value it has already computed. The
final expression therefore does not see the children's mutations: to use
a child's result, wait for it in a nested scope. If the scope is
cancelled or times out after the value was computed, the scope returns
the cancel or the timeout, not that value. This rule also applies to
`parallel for`. In 0.1.14 a final expression that produces a value runs
after all children have joined. The rule judges by belonging to the body,
not by the shape of the last line: a statement, a value-producing
expression, a tail block `{ ...; v }` with everything inside it, and a
tail arm of `match` or `if` with its body all count.
[Evaluation order test](../spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv).

The final value may own a resource. When the scope times out or is
cancelled, the caller never receives that value, and the scope releases
the resource itself: exactly once, through the usual `@cleanup` entry, and
before the caller's handler. The handler runs once and has nothing left to
release. A scope that completes does not release anything: the value
belongs to the caller, who releases it as any owned value is.
[D188](decisions/03-syntax.md#current-d188)
[Resource release test](../spec_tests/conformance/standalone/supervised_tail_consume_release.nv)
(arrives with the code of the rule; until then the resource is lost).

The same holds when the join finds that a child failed: the resource of
the tail value, still owned by the scope, is released exactly once, before
the failure reaches the caller. This case has a fixture of its own, apart
from the expired-scope one; the two are kept separate.
[D188](decisions/03-syntax.md#current-d188)
[Child failure release test](../spec_tests/conformance/standalone/supervised_tail_consume_release_child_fail.nv).

Suspending a fiber lets the runtime run other fibers.
[D14](decisions/06-concurrency.md#current-d14)

## Channels and `select`

`Channel[T].new(capacity)` returns a pair
`(ChanWriter[T], ChanReader[T])`. Capacity must be positive. This built-in
channel is being replaced by `Chan[T]` of `std.concurrency.nvchan`
(`Chan[T].new(cap)` gives a pair with `.tx` and `.rx`). The built-in channel
stays through every patch release of the minor that first warns about it;
its earliest removal is the next minor (`0.1.16` if the warning ships in
`0.1.15`). No warning is issued yet.
[D510](decisions/06-concurrency.md#current-d510)
`send` transfers ownership of the value and waits for space in a
full buffer. If the channel is closed, `send` returns `false`. `recv()` returns
`Some(value)` for a received value and `None` once the closed buffer
is empty. An operation that completed before a cancel was observed
returns its result: `recv` hands over a value that was already copied in,
`send` returns `true` once the receiver has taken the value, and in
`select` only a fired arm outranks the cancel.
Cancellation alone never closes a channel, returns `None` or `false`, or
selects an arm. Without a transfer the ordinary wait cancellation rule applies.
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
