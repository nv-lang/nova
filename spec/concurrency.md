# Concurrency

> The English and Russian editions carry equal authority.

Under [D517](decisions/06-concurrency.md#current-d517), plain `spawn` and `detach` may migrate even inside `main`. Select the main or current thread with `#thread(main)` or `#thread(same)`. Select a dedicated thread or the blocking pool with `#thread(new)` or `#thread(pool)`. The owner services bound tasks through cleanup. Process exit retains its bounded wait.

## Structured scopes and tokens

Use `spawn` to start a child fiber in the enclosing `supervised` scope.
The scope waits for its registered children before it exits. The entry
point `main` has an implicit scope. [D92](decisions/06-concurrency.md#current-d92)

Use `detach` for a fiber that the enclosing scope does not join. [D50](decisions/06-concurrency.md#current-d50)

`spawn` is a statement of type `()`. A binding such as
`ro child = spawn { … }` is invalid. A direct call may suspend the
calling fiber.
Suspension itself is ambient. See [effects](effects.md) for call restrictions.
[D50](decisions/06-concurrency.md#current-d50) · [D62](decisions/04-effects.md#current-d62).
The default of a record field takes its effects at the place of construction.
With empty braces the effects are those of what `Name {}` resolves to: the
defaults of the record, or the call `Name() {}`
([D521](decisions/02-types.md#current-d521)).

> **Nova Oracle limitation.** Assigning the result of `spawn` can pass checking but
> fail during C compilation.

Ordinary functions declare `Detach` in their effect row for direct launches
and calls that require it. `forbid Detach` rejects both. `with Detach` and
`effect Detach` are rejected before C generation. The scheduler launches orphan
fibers and reports their failures on stderr under LogAndDrop.

A handler operation's contract carries the Detach permission required by
its direct and transitive launches. Check it at the invocation, including
through a wrapper or module boundary. Creating or installing the handler
does not invoke the operation. The same test-root, declaration and forbid
rules apply at the call.
Thread and exclusivity requirements also follow the selected operation.
D517 placement can satisfy a compatible owner requirement.
[D414](decisions/06-concurrency.md#current-d414).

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

> **Nova Oracle limitation.** The [prelude](../std/src/prelude/concurrency.nv#L149)
> uses `Finished(value)` for `Completed(value)` and `Aborted` for `Cancelled`
> (D455). Reusing an already cancelled token skips the body each time and returns
> `Aborted`.

**Process signals (D92).** By default Nova preserves OS dispositions for SIGINT and SIGTERM. On Linux with Boehm the first successful `AppEvents.shutdown_token()` activates delivery for the rest of the process, even when called by a library. Imports and queries do not activate it. Each signal switches separately during installation. Cancellation or collection of the last token never restores the old handlers. Set `shutdown = "managed"` in the root `[runtime]` section for delivery before main.

**Shutdown tokens (D75/D92).** Each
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

When cancellation interrupts an unmasked wait, the backend first finishes
its safety protocol. The operation releases any resources it has not
transferred. The wait then raises `CANCEL` with the scope's reason
in the owner or child fiber, even inside a nested helper. Ordinary code
after the wait does not run. Each layer runs its protected cleanup once.
A mask defers delivery until the next unmasked suspension point.

This rule covers `Child.wait()` and `Command.run()`. When structural
cancellation interrupts an unmasked wait, the caller does not receive
`Err(Interrupted)`. If the operation finishes before cancellation is
delivered, its ordinary return contract applies. The value
`ErrorKind.Interrupted` alone does not imply structural cancellation.

If a timeout interrupts the wait, the outer `Fail[TimeoutError]` handler receives the timeout. [D453](decisions/04-effects.md#current-d453) → [D492](decisions/04-effects.md#current-d492) ·
Wait interruption rule [D442](decisions/06-concurrency.md#current-d442)

On Windows, `Command.start()` with `Tree.Group` places the child in a Job Object before its first instruction. If the system cannot assign the job, the program never starts. This covers descendants created immediately at startup.

A deadline sets the time of the request. Cleanup and uninterruptible work
may take longer. If the compiler proves that a path under an explicit or
inherited deadline cannot be interrupted, it issues a warning. A timed
scope's deadline still governs waits registered after it expired, including
waits in nested scopes. Cancellation leaves completed external effects intact.
The operation and scope contracts determine the outcome.
[D442](decisions/06-concurrency.md#current-d442),
[D501](decisions/06-concurrency.md#current-d501),
[D188](decisions/03-syntax.md#current-d188)

If cancellation interrupts a `Barrier.wait_with_action` action, the
round becomes broken. If cancellation interrupts the initializer of a
`Once`, `OnceCell`, or `Lazy`, initialization fails. `Once` becomes
`Poisoned`. `OnceCell` and `Lazy` leave the cell empty and rethrow
`CANCEL`.
[Barrier](decisions/06-concurrency.md#d170-coordination-primitives--semaphore--barrier--countdownlatch--condvar-plan-1034) ·
[Single initialization](decisions/06-concurrency.md#d171-once--oncecell--lazy--single-initialization-primitives-plan-1035).

## Fiber boundaries

The ordinary capture check applies at `spawn`, `parallel for`, and `detach`.
Immutable views can cross a fiber boundary for reading. A mutable capture
requires a type that permits safe mutation through aliases. A mutable
scalar alone does not meet that requirement. The compiler must verify
that every mutating operation of a shared mutable type is atomic or
protected. The safety requirement also applies at a `#thread(pool)` boundary.
For a function value read from a parameter, field, local, pattern or
factory result, the slot must explicitly forbid every marker effect,
including `Exclusive` and `SameThread`. An indirect call has the same
requirement. Only unbound data can cross between different owners.
The main thread and a resource's creation thread must be distinguished.
The compiler rejects an unproven owner, even at an FFI boundary.
Resumption and cleanup, including cancellation, preserve the owner. Without the
required prohibition the compiler reports `E_FIBER_UNSAFE_CALL`.
The switch `NOVA_FIBER_INDIRECT` and the diagnostic
`E_FIBER_INDIRECT_CALL` have been retired. See the [marker rules](effects.md).

Copying, wrapping, extracting or returning an existing handle preserves
its origin. Different names, types or calls to an unknown factory do not
prove independence. A structured group may use a proven isolated resource
directly or through a resolved wrapper. From launch until guaranteed
join, the child's accesses must be disjoint from those of siblings and
the parent's continuation, including the tail expression (D414 §4).
After join the caller may again use a live resource it still owns.
Join does not restore moved values. Unknown origins, unproven isolation
and opaque `Exclusive` calls without a contract prevent transfer.
Capture checks, slot prohibitions, D503 and `SameThread` still apply.

A `test` body grants the static permission for direct and transitive Detach,
including calls through wrappers (D414 §2). Unhandled effects other than
`Detach` still produce a warning, elevated to an error under `--strict-effects`
(№2670, [D62](decisions/04-effects.md#current-d62)). In a `Detach Time` row,
this rule still applies to `Time`, including effects inferred for a private callee. D493 and `SameThread` apply independently.

The ordinary-effect bound `[E forbid X]` rejects a value whose known row
contains `X` (for example, `Db`) independently of fiber placement and lexical D63 checks.

[D415](decisions/06-concurrency.md#current-d415) → [D446](decisions/06-concurrency.md#current-d446) → [D493](decisions/04-effects.md#current-d493)

In E6 `#thread(new) fn work(x int) -> int { return x }` declares an
entry with a Nova body. Each direct call `work(42)` starts a fresh OS
thread with a distinct owner. A resolved import or alias is valid.
Taking the function as a value, calling it indirectly or combining it
with `extern`, `#thread(pool)` or `#realtime` is invalid. D493 checks arguments,
captures and the result. The entry does not inherit the caller's owner.
The caller suspends without blocking a worker while the dedicated thread
runs and cleans up. Cancellation reaches the child. The caller observes
a result, failure or cancellation only after the thread joins.

The check examines what closures capture and values that contain
those closures. If a closure captures mutable state without synchronization,
it belongs to one fiber. This rule also applies if the closure crosses
the boundary indirectly, such as through a record field. A handler that
can run in a child fiber follows the same capture restrictions.
This restriction includes an outer `Fail` handler that runs after the join.
[D415](decisions/06-concurrency.md#current-d415) → [D441](decisions/06-concurrency.md#current-d441)

A child started by `spawn` or `parallel for` inherits the handler bindings
active at launch. When the child installs a new binding, it changes only
that child's handler stack. The capture restrictions also apply to an
already constructed handler installed around the launch.
For `Fail`, only handlers local to the child run there. An outer `Fail`
remains subject to capture restrictions even when the owner invokes it.
D80 · [D441](decisions/06-concurrency.md#current-d441).

### Transfer at launch

For `spawn consume` and `detach consume`, apply the first matching rule
at launch.

1. Tracked ownership passes to the child regardless of representation.
   The parent loses the source. Exactly one owner is responsible for
   cleanup on success, failure, cancellation and explicit close.
2. If the value is independent throughout its fields and elements, the
   form with `=` gives the child a snapshot and leaves the source available
   to the parent. Without `=`, the named binding itself moves. Independent
   copies remain available.
3. For other objects the compiler must prove isolation of all reachable
   mutable data within the function. Every related reference must be known
   on every path. An unknown escape or another capture of the same group
   prevents transfer. Permission to share alone does not prove isolation.
   The parent permanently loses all related bindings. The child receives
   the same object with its type permissions and D446 restrictions.
   No new cleanup obligation arises.

A list can combine resources and isolated objects. The entire list is
checked against one initial state and transferred as a unit. Repeating a mutable group and writing
`a, b = expr` are forbidden. Right-hand names resolve in the outer scope.
An identifier's value is fixed at launch. For a compound expression,
captured operands are checked too. Transfer preserves which side performs
effects. References to the parent frame cannot outlive it.
Transfer does not create a temporary borrow until the group finishes.

An ordinary [cleanup block](runtime.md#scope-cleanup) requires `Cleanup[E]`
even inside a fiber.
[D415](decisions/06-concurrency.md#current-d415) → [D503](decisions/06-concurrency.md#current-d503)

Scope cleanup follows the [runtime rules](runtime.md). [D188](decisions/03-syntax.md#current-d188) → [D314](decisions/03-syntax.md#current-d314)

## Mutex lock isolation

For a user-defined `#share` type, the compiler checks protection of
shared mutable state along every access path, including methods exposed
through protocols. The following rules for lock-protected fields apply
to `Mutex`.

> **Nova Oracle limitation.** The compiler checks fields protected by explicit
> locks. For an ordinary mutable field, `#share` may allow a mutable capture without
> synchronization.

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

The block form `mutex.with_lock() { … }` follows the same protection
rules as the call with an explicit closure. The presence of a value in the result
of `try_lock` or `lock_for` alone does not prove that its guard is live.

`Condvar.wait` and `Condvar.wait_for` temporarily release the supplied
`Mutex` and reacquire that same lock before returning. Release ends
the lifetime of all existing views guarded by that lock. Reacquisition
allows fresh projections. Other locks keep their protection. Each wait
inside `Condvar.wait_until` follows this rule. The predicate runs under
the live guard of the supplied lock. Checked contracts carry this effect
across calls and module interfaces.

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
that installs valid isolated replacement state before unlock. This applies
on every exit path, including failure and cancellation. Copying a handle that
retains a mutable alias does not create an independent copy. Ordinary value
copies follow D32. A shallow wrapper copy can still hold the old mutable
graph after a field is replaced in the original wrapper. A copied mutex
handle gives no proof that the wrappers share one protected location.
An independent clone follows D230 and its checked implementation contract.
A `Chan[T]` send arm copies like `ChanTx.send` and can retain
the argument's aliases after the call. The same checked retention effect
applies on the ready and parked paths. A protected view that retention could
carry past its guard is rejected. An independent copy made under the guard
can be sent.
A handler that a callee installs from an `Effect[E]`
argument is judged for capture at every call.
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
[Timeout and success fixture (stdout)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/supervised_tail_consume_release.nv) ·
[Child failure fixture (stdout)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/supervised_tail_consume_release_child_fail.nv).

A failure that escapes the child's local handlers reaches the supervisor.
After joining the children, selecting the primary failure and completing
mandatory cleanup, the owner delivers a primary `USER` or `USER_TYPED`
failure once to the matching outer `Fail` handler in its own fiber.
The type, payload and `suppressed()` entries survive delivery. If no handler
matches, propagation continues across each enclosing scope by the same
rule. Neither `PANIC` nor `CANCEL` invokes `Fail`.

When failures compete for escalation, the ranks in descending order are
`PANIC`, `USER` and `USER_TYPED` at the same rank, then `CANCEL`. The first
failure at the highest rank becomes primary. `suppressed()` excludes
induced sibling cancellations and failures handled with `Stop`. Other distinct secondary
failures are reported in spawn order.

A `Supervisor` handler can choose `Stop` to let the scope continue without
escalating that child's failure, or `Escalate` to request sibling cancellation
and propagate the primary failure after joining. The handler may raise a
failure, which enters primary selection. The handler may neither suspend
nor use `interrupt`.
[D414](decisions/06-concurrency.md#current-d414) · [D416](decisions/06-concurrency.md#current-d416).

Suspending a fiber lets the runtime run other fibers.
[D14](decisions/06-concurrency.md#current-d14)

## Channels and `select`

`Channel[T].new(capacity)` returns a pair
`(ChanWriter[T], ChanReader[T])`. `Chan[T].new(capacity)` from
`std.concurrency.nvchan` returns a pair with fields `.tx` and `.rx`.
Both constructors require positive capacity. Built-in `ChanWriter[T].send`
consumes its argument. `ChanTx[T].send` copies the value and may retain
aliases reachable through it. The same ownership rules apply to send arms
in `select`. Either send waits for space in a full buffer and returns
`false` on a closed channel. `recv()` returns
`Some(value)` for a received value and `None` once the closed buffer
is empty. For a built-in endpoint with an explicit element type `T`,
`send` and `try_send` require a compatible value, and `recv` and
`try_recv` return `Option[T]`.

If the value has already been copied into the waiter record or buffer,
`recv` returns it even if cancellation arrives before the fiber resumes.
If no transfer took place, cancellation applies. If the receiver took
the value, `send` returns `true`. In `select`, a fired arm preserves its
result. An arm that is only ready yields to cancellation.
Without a transfer or a fired arm, cancellation leaves the channel open
if it was open. It neither returns `None` or `false` nor selects an arm.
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

Use `tx.send(value) => { … }` for a send arm. A false `if` guard
disables its arm. When no enabled arm is ready and no default is present,
`select` waits if an arm can still complete. If every channel operation
is exhausted, `select` panics with `select: all channels closed`. With no default, a lone
`None` arm also panics on a closed channel with values left in its buffer.
[D94](decisions/06-concurrency.md#current-d94) · [D414](decisions/06-concurrency.md#current-d414).

> **Nova Oracle limitation.** For built-in channels a lone `Some` arm with a false
> guard can keep waiting. A waiting `None` arm with a true guard can fire on close
> before the buffer is empty. With `std.concurrency.nvchan`, if all guards are false
> and there is no default, the runtime panics with `select: no enabled arm`.

See the draft migration plan in [D510](decisions/06-concurrency.md#current-d510).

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

The program prints these lines.

```text
true
7
closed
```

## Synchronization and memory ordering

### Acquiring and releasing locks

`Mutex.new()` grants exclusive access in FIFO order. Use `new_unfair()`
when FIFO order is unnecessary. `RwLock.new()` admits multiple readers
or one writer and prioritizes writers. Use `new_reader_priority()` to
prefer readers. Both lock types accept a `ro` receiver. A blocking
acquisition suspends the fiber on contention.

| Acquisition | Guard | Immediate attempt | Timed attempt |
| --- | --- | --- | --- |
| `Mutex.lock` | `MutexGuard` | `try_lock` | `lock_for` |
| `RwLock.read` | `ReadGuard` | `try_read` | `read_for` |
| `RwLock.write` | `WriteGuard` | `try_write` | `write_for` |

The last two columns return an `Option` containing the guard in the second
column. Failure or timeout gives `None`. Timed attempts take a `Duration`.
In the `Some(consume g)` arm, call `g.unlock()` exactly once or transfer
ownership. Pattern bindings receive no automatic cleanup. The helpers
`with_lock`, `with_read` and `with_write` hold the lock during a call.

`ReentrantMutex` takes a mutable receiver for acquisition and release.
The same fiber can acquire it repeatedly. Each successful `lock()`,
`try_lock()` or `lock_for(d)` adds one level. Balance each level with
`unlock()`. Use `lock_count()` to inspect the depth.

A plain mutex is nonreentrant. Releasing another fiber's `ReentrantMutex`
panics. Release `Mutex` and `RwLock` by calling `unlock()` on their guards.
Replace `Once.run()` and `Once.done()` with `call_once` or `start` with
a `OnceGuard`.
D169 · D174.

### Permits and coordination

`Semaphore.new(n)` starts with a nonnegative permit count. Waiters
queue in FIFO order. `acquire()` returns a `Permit` and `try_acquire()`
returns `Option[Permit]` without waiting. Consume a permit with
`release()` or transfer it into a binding eligible for automatic cleanup.
A name bound by `Some(consume p)` gets no automatic cleanup.
`acquire_for(d)` returns `Option[Permit]`. Release the permit on success.
Pair `acquire_n(n)` with `release_n(n)`. The available count is a snapshot.

A negative initial count panics. Releasing extra permits can raise the
count above its initial value. `try_acquire()` returns `None` if another
waiter is queued. Use `with_permit` to hold a permit during a call.

`Barrier.new(n)` requires at least one participant. Each round assigns
arrival indices from zero through `n - 1`. With `wait_with_action`,
the last arrival runs the action before releasing the others.
A timeout in `wait_for(d)` returns `None` and breaks the round.
Cancellation also breaks the round. Check `is_broken()` and use
`reset()` to start a fresh round.

An interrupted action does not count as completed. Calling `wait()` on
a broken barrier fails.

`CountDownLatch.new(n)` requires a positive count. `count_down()` and
`count_down_n(k)` stop at zero. Once open, the latch stays open.
A nonpositive argument to `count_down_n` leaves the latch unchanged.
`await()` waits for zero. `try_await()` checks immediately and
`await_for(d)` returns whether the latch opened within the interval.

Call `Condvar.wait(m)` with the mutex held. The wait atomically releases
the lock and parks the fiber. Normal return requires reacquisition.
A wake can occur without notification. Check the predicate in a loop
or use `wait_until`. For a `Mutex`, `wait_for(m, d)` returns a
`WaitResult` of `Notified` or `TimedOut`. With a `ReentrantMutex`,
`wait` releases all levels and reacquires just one. This overload warrants
`W_REENTRANT_CONDVAR_RECOMMEND`. `notify_one()`
wakes the oldest waiter and `notify_all()` wakes all waiters.
Waiting without holding the mutex is a runtime error.
D170.

### Single initialization

`Once.call_once` publishes completion after successful initialization.
With `start()`, the winner receives `Some(guard)`. A `OnceGuard` has no
automatic cleanup. Call `commit()` to publish completion or `abort()`
to poison the instance. Both calls consume the guard and wake waiters.

`OnceCell.get()` returns an option. Only the first successful `set(v)`
stores the value. `get_or_init(f)` initializes an empty cell. Recursive
initialization of the same cell panics. `take()` removes a completed
value. Synchronize it externally with concurrent initialization.
`Lazy.new(f)` stores the initializer. `force()` obtains the value and
`is_forced()` reports completion. See the delivery and cleanup section
for cancellation during initialization.

A competing `start()` waits for initialization and returns `None` on
success. After `abort()`, further attempts panic. A panic in the body
of `call_once` or the initializer of `Lazy` permanently poisons that
instance. A panic in `get_or_init` leaves the cell empty for a retry.
`set` reports success as a boolean. `take()` returns `None` for an
empty cell or while initialization is in progress.
D171.

### Calling context and atomics

Operations marked `#parks` are forbidden in both `#realtime` and
`#thread(pool)` functions. A `#wakes` operation such as `MutexGuard.unlock`
is forbidden in `#realtime` but allowed in `#thread(pool)`. Both contexts
allow `Mutex.try_lock` and `OnceCell.get`.

| Operation | `#realtime` | `#thread(pool)` |
| --- | --- | --- |
| `Mutex.lock`, `RwLock.read` and `write`, `Semaphore.acquire`, `Condvar.wait`, `Barrier.wait`, `CountDownLatch.await`, `Once.call_once`, `OnceCell.get_or_init`, `Lazy.force` | `E_REALTIME_SYNC_PARK` | `E_BLOCKING_SYNC_PARK` |
| `Condvar.notify_one`, `notify_all` | `E_REALTIME_SYNC_WAKE` | `W_BLOCKING_NOTIFY_RISK` |
| `Mutex.lock_for` | `W_REALTIME_TRY_LOCK_FOR_TIMER` under D172 | Allowed |
| `RwLock.read_for`, `write_for`, `ReentrantMutex.lock_for` | Forbidden | Forbidden |
| `OnceCell.set`, `Once.is_completed`, `Lazy.is_forced` | Allowed | Allowed |

Mark a user function that parks with `#parks`. The classification does
not propagate automatically through unannotated functions. Within
`#realtime`, a method without a synchronization annotation is treated
as potentially parking.
[D172](decisions/06-concurrency.md#current-d172)

Atomic operations without explicit ordering use `SeqCst`. A paired
`Release` and `Acquire` establish happens-before. `Relaxed` provides
atomicity of the operation; `fence(Relaxed)` imposes no ordering.
Loads reject `Release` and `AcqRel`, and stores reject `Acquire` and
`AcqRel`. The compiler checks literal orderings and the runtime checks
dynamic values.
D167 · D168.

For integer and Boolean atomics, `compare_exchange` and
`compare_exchange_weak` return `Ok(())` on replacement and `Err(actual)`
with the observed value on failure. The weak operation may fail even
if the observed and expected values agree. Failure ordering cannot
be `Release` or `AcqRel`. The machine-word atomics are `AtomicInt`
and `AtomicUint`.
D425 · D426.

## Thread pool limits

The fiber arena is per worker (D233). In the `[runtime]` section of
`nova.toml`, `fiber_stack` sets the stack size per fiber and
`fibers_per_worker` sets the slot count per worker. The defaults are
4 MiB and 16,384 slots on 64-bit targets (64 slots on 32-bit targets). At startup `NOVA_FIBER_STACK` and
`NOVA_FIBERS_PER_WORKER` override the corresponding build settings.
Stack sizes round up to pages and slot counts to multiples of 64.
Values outside the supported range are clamped with a warning.

The M:N scheduler is enabled before `main` by default (D138).
Set `NOVA_AUTOARM=0` for cooperative scheduling until an explicit
`runtime.init(n)`. Under D137, `runtime.is_initialized()` indicates
that scheduling is enabled. Before the pool starts, the last call
to `init` sets the limit. Later calls leave it unchanged and emit
a diagnostic on standard error.

D502 replaces the full startup allocation of D451 with growth on demand.

> **Nova Oracle limitation.** With automatic startup and `NOVA_MAXPROCS=3`, all
> three workers may already exist before the first `spawn`. A later
> `runtime.init(4)` can have no effect.

A positive argument to `runtime.init(n)` sets the worker limit.
Otherwise the runtime uses `NOVA_MAXPROCS`, then the available processor
count. An invalid environment setting triggers a diagnostic and automatic
detection. The limit ranges from 1 to 1024. `runtime.maxprocs()` reports
the limit and `runtime.worker_count()` reports the number of running
workers. `NOVA_BLOCKING_THREADS` sets the blocking pool limit, which
defaults to 64.

The pools are required to add threads on demand up to their limits.
A wait for capacity is cancellable and counts against the scope deadline.
Preparing a thread leaves timers, cancellation and work on existing workers
free to proceed.
D136 · D502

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

The program prints one line.

```text
timed out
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
D93 ·
[D447](decisions/02-types.md#current-d447)

The examples of the decisions of this chapter write a named argument of an attribute as `name: value` ([D524](decisions/03-syntax.md#current-d524)); the Oracle refuses the former spelling with `=`.
