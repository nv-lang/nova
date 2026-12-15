# Runtime semantics

> The English and Russian editions carry equal authority.

## Memory and resource ownership

Nova manages memory by default. Resource ownership governs when a
value can be used and when cleanup runs.
[D6](decisions/05-memory.md#current-d6)

A function with a `consume` parameter, or a method with a `consume`
receiver, takes ownership. The source binding is unavailable after
the transfer. Introduce a local owned binding with `consume x = expr`.
[D131](decisions/05-memory.md#current-d131) · [D180](decisions/05-memory.md#current-d180)

### Automatic cleanup

On each exit path, determine who still owns the resource. Where
automatic cleanup does not apply, satisfy the obligation by consuming
the value or transferring ownership on every path.

| Binding | When the compiler inserts `@cleanup(outcome)` |
| --- | --- |
| Single-name local `consume x = expr` | The type has a `@cleanup` method. The method may have effects. |
| A `consume` parameter of a function, typed closure or typed handler operation, or the result binding in `consume out = consume s { … }` | All three conditions must hold. The body is a block, the type is a non-container and `@cleanup` has an empty effect row. An expression body `=> expr` does not qualify. |
| Pattern binding, including a `match` arm, `if let` or loop pattern | No automatic cleanup. Each loop iteration creates a fresh obligation. |

The short form `|x| …` does not declare a typed `consume` parameter.
A local binding is cleaned up when its enclosing scope ends. In a loop
body this happens on each iteration, including exits through `break`
and `continue`. Both exits have outcome `Success`.

Automatic cleanup does not traverse fields or container elements or
apply to discarded temporaries. No such rule is established for a
`consume` receiver.

The effects of inserted cleanup are direct effects of the function.
Declare them explicitly on an `export fn`. If cleanup can fail, include
`Fail[E]` in the signature. After a successful body, cleanup failure
propagates from the function. If the body failed or panicked, the
cleanup failure is attached to the original cause.

Returning the value itself, passing it to a `consume` parameter or
calling a consuming method disarms cleanup at the source only on the
path taken. The selected overload determines the mode. If it is
unknown, all overloads must require `consume` at that position to
disarm cleanup. A variant constructor such as `Ok(r)` takes ownership
of a local resource. On entry to `consume x { … }`, the block takes
responsibility for cleanup and transfer of the result.

Storing a resource in a record requires a `consume` field. An ordinary
field of another type cannot retain an alias to the resource.
In both explicit and shorthand `consume` field initializers,
ownership transfers when construction of the receiving record succeeds.
If another field fails before then, the source retains the resource.
In a nested literal, protect the completed inner record if a later
outer field can fail, or compilation fails. Explicit `defer` actions
remain registered. Transfer is forbidden if an action already owns
the resource or still accesses it.
[D133](decisions/02-types.md#current-d133) → [D432](decisions/02-types.md#current-d432)

## Scope cleanup

`defer { … }` registers a cleanup action for the enclosing scope.
Actions run in reverse registration order when control leaves the
scope, including on return, failure, panic or interruption.
Process exit through `exit` bypasses scope cleanup.
[D314](decisions/03-syntax.md#current-d314)

Use `consume x = expr { … }` to bind a resource for one scope, or
`consume x { … }` for an existing owned binding. If the scope still owns the resource on exit, it cleans up the
resource once. After a transfer, the new owner is responsible for cleanup.
[D188](decisions/03-syntax.md#current-d188) → [D314](decisions/03-syntax.md#current-d314)

Nested `consume` scopes clean up from the innermost scope out.
Cancellation delivery is deferred until resource cleanup finishes.
At scope entry the runtime selects the first available warning threshold
from the resource's `WithExitTimeout`, the active `Application` and
the fallback of 5000 ms. Only cleanup time counts. At the first
suspension point after the threshold is exceeded, the runtime warns
once on stderr and continues cleanup. The
[exit event](effects.md#observing-cleanup) reports the duration and
whether cleanup exceeded the threshold.

In `#realtime` the runtime skips threshold selection. The cleanup
method must be `#realtime` and cannot suspend.
[D188](decisions/03-syntax.md#current-d188) · [D198](decisions/03-syntax.md#current-d198)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_cleanup_order_example.nv -->

```nova
module standalone.spec_cleanup_order_example

fn work() Io -> int {
    defer { println("first cleanup") }
    defer { println("second cleanup") }
    println("body")
    return 7
}

fn main() Io -> () {
    ro result = work()
    println(result)
}
```

## Panic and process exit

`panic` and `assert` are available in every module. A failing
assertion raises a panic. Scope cleanup runs while panic unwinds.
[D13](decisions/08-runtime.md#current-d13) · [D314](decisions/03-syntax.md#current-d314)

`exit(code, msg)` writes a nonempty message to stderr and terminates
the process with the supplied code without unwinding the stack.
Perform required cleanup before calling it. The treatment of
`Application` finalizers remains
[open](../docs/plans/296-spec-findings.md#31-финализатор-application-при-выходе-из-процесса).
[D13](decisions/08-runtime.md#current-d13) · [D195](decisions/04-effects.md#current-d195)

[Panic and cleanup test](../spec_tests/conformance/standalone/p679_assert_message_survives_cleanup.nv).

### Returning from `main`

The body of `main` runs in an implicit `supervised` scope. After the
body returns, the runtime drains the root scope. Calling `exit(code, msg)`
bypasses this wait.
[D92](decisions/06-concurrency.md#current-d92)

In Oracle 0.1.15 the worker pool shuts down on return from `main`
after the root scope finishes. Calling `runtime.shutdown()` returns
immediately without stopping or restarting the pool. It reports
`has no effect` on stderr from the main flow or `refused` from a
fiber on a worker.

Detached fibers can keep working during the `NOVA_EXIT_GRACE_MS`
interval. The release requests cancellation of remaining fibers
when the interval expires and reports them on stderr. The default is
1000 ms. Zero disables waiting. After requesting cancellation, the
runtime waits up to the configured interval again, capped at 1000 ms.
The process can exit with the code from `main` while fibers remain.
The specification leaves the
[cancellation order](../docs/plans/296-spec-findings.md#24-начало-действия-vela-и-завершение-процесса)
unresolved.
[D50](decisions/06-concurrency.md#current-d50) · [D92](decisions/06-concurrency.md#current-d92) · [D136](decisions/06-concurrency.md#current-d136)

## Parameter modes and fields

An unmarked parameter has mode `ro`. Mode `mut` permits changes
to the caller’s value, and `consume` transfers ownership.
Assigning to a field requires mutable access. A `ro` field remains
read-only through a mutable binding. [D32](decisions/02-types.md#current-d32) ·
[D36](decisions/02-types.md#current-d36) → [D175](decisions/02-types.md#current-d175)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_parameter_modes_example.nv -->

```nova
module standalone.spec_parameter_modes_example

type Account {
    ro id int
    balance int
}

fn deposit(mut account Account, amount int) {
    account.balance += amount
}

fn read_balance(account Account) -> int => account.balance

fn main() Io -> () {
    mut account = Account { id: 1, balance: 100 }
    deposit(account, 50)
    println(read_balance(account))
}
```

## Value placement and passing

Under D488, escape analysis determines whether the value outlives
its frame. A non-escaping value is placed on the stack. A returned
aggregate can be constructed in the caller’s buffer under D473.
[D473](decisions/08-runtime.md#current-d473) → [D488](decisions/02-types.md#current-d488)

A `ro` parameter, receiver or result is passed by copy up to and
including three machine words. Larger values use a pointer to the
caller’s storage. A `mut` parameter or receiver uses a pointer at
any size. [D32](decisions/02-types.md#current-d32) → [D488](decisions/02-types.md#current-d488)

A function with `#realtime nogc` follows the suspension and
allocation restrictions in [D172](decisions/06-concurrency.md#current-d172).

See [D6](decisions/05-memory.md#current-d6) for the rules on explicit
allocation regions.

## Caller location

`caller_loc()` gives a `CallerLoc` record with the file path and
line number of the expression. As a parameter default it refers
to the call site. To preserve that location through wrappers,
pass the record explicitly to the next function. An `ensures`
failure points to the function whose result it checks.
[D468](decisions/08-runtime.md#current-d468)

[Caller location test](../spec_tests/conformance/standalone/m280_e1_caller_loc_here.nv).
