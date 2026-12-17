# Effects

> The English and Russian editions carry equal authority.

## Declaring and handling effects

An effect declares operations. A handler provides their implementation.
Use an effect if the caller must be able to choose the implementation
with `with`. Use a protocol if the operations belong to the value's
type. An effect type declares operation signatures and has no fields.
A handler can capture the state it needs. [D61](decisions/04-effects.md#current-d61) · [D62](decisions/04-effects.md#current-d62)

Write the effect list after the parameters and before `->`. In the
example, `read_counter` calls the `Counter` operation directly and
declares `Counter`. The `with` block installs the handler for the body
and the functions called from it. The program prints `42`.
[D28](decisions/04-effects.md#current-d28) · [D61](decisions/04-effects.md#current-d61)

<!-- nova-example: ../spec_tests/conformance/standalone/effects_handler_example.nv -->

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
that matches the effect declaration. The compiler can infer parameter types from the declaration. If the effect has one operation, you can use
a lambda as the handler. [D31](decisions/04-effects.md#current-d31) ·
[D142](decisions/02-types.md#current-d142) ·
[D61](decisions/04-effects.md#current-d61) → [D434](decisions/04-effects.md#current-d434)

A handler operation's normal result must match the declared result of
that operation. The final expression of the body determines the type
of the `with` block. If the handler leaves the block with
`interrupt value`, the value must be compatible with that block type.
[D61](decisions/04-effects.md#current-d61)

The effect name identifies an effect in a function signature. Qualify an
operation with that name to call it through the active handler. In a
value expression, the effect name denotes the active handler.
[D61](decisions/04-effects.md#current-d61)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_handler_result_example.nv -->

```nova
module standalone.spec_handler_result_example

type Counter effect {
    fn read() -> int
}

fn main() Io -> () {
    ro normal_handler = effect Counter {
        read() -> int => 42
    }
    ro normal = with Counter = normal_handler {
        ro n = Counter.read()
        "count: ${n}"
    }
    println(normal)

    ro early_handler = effect Counter {
        read() -> int => interrupt "unavailable"
    }
    ro early = with Counter = early_handler {
        ro n = Counter.read()
        "count: ${n}"
    }
    println(early)
}
```

## Effects in the standard library

| Effect | Operations |
| --- | --- |
| `Fail[E]` | Raise a failure of type `E` |
| `Io` | Read or write the console |
| `Fs` | Access the file system |
| `Net` | Access the network |
| `Db` | Access a database |
| `Time` | Read clocks and wait |
| `Random` | Generate random values |
| `Os` | Access the operating system |
| `Proc` | Start and control child processes |
| `AppEvents` | Receive an application shutdown request |

Process operations are described in [D453](decisions/04-effects.md#current-d453)
and [D492](decisions/04-effects.md#current-d492). For detached fibers, the
signature uses the reserved effect name `Detach`.
[D50](decisions/06-concurrency.md#current-d50)

Use `OpenOptions.new().read(true).regular(true).no_follow_final(true).open(path)` for a protected File.
Only both flags together enable stdin. With read-only access on Linux, regular alone follows final links to regular files. No-follow alone also admits directories for metadata. Checked opens never wait for a FIFO writer. Trust parent directories.
`Ports.stdin` transfers its current offset or returns a RejectedFile with the original file. Call `rejected.into_file()` once to consume the rejection and retrieve that file. Close it under its original provider.
The launch checks compatibility. Reuse the command with fresh resources.
Custom `Fs` and `Proc` handlers must implement the new operations in D492.
Existing calls to `cmd.start()` remain valid.

## Effects in function types

A slot for a function value lists the required minimum effects. A value
can fill that slot if it declares every effect the slot requires and
the rest of the signature is compatible. An empty effect list on the
slot accepts any effect list. Storing or passing the function preserves
its effect obligations. The checker applies those obligations at the
call. Use `forbid` to restrict which effects may run in a block.
[D448](decisions/04-effects.md#current-d448) · [D63](decisions/04-effects.md#current-d63)

### Restricting effects

In `forbid X { … }`, the compiler rejects a call whose declared
direct effects include `X`. Several effects in the block are separated
by spaces, as in a function type's effect row; a comma is not a separator. It also rejects installing a handler
for `X` in the block. If execution reaches a forbidden operation,
the runtime stops it.

The file attribute `#forbid Net Fs` forbids the listed effects in a
file. Its effects are separated by spaces in the same way, and a comma
is not a separator there either. Until 2026-12-09 the norm prescribed
a comma and the compiler accepted it; the space is the owner's choice
of a uniform separator, and the compiler moves to it in a separate
pass.
[D63](decisions/04-effects.md#current-d63) ·
[Runtime restriction test](../spec_tests/conformance/standalone/r1916_forbid_runtime_barrier.nv).

## Declaring direct and transitive effects

If an exported function calls an effect operation directly, declare
that effect in its signature. For a private function, the compiler can
infer direct effects from the body. The compiler counts the effects of
an inserted `@cleanup` call as direct effects of the function that
owns the resource. If the cleanup can fail, the signature must account
for the corresponding `Fail[E]`. A `consume` parameter of a function or
closure, and the result binding of a consume scope, are cleaned the same
way; the rule that admits them requires an effect-free `@cleanup`, so
their inserted call adds nothing to the signature.
[D28](decisions/04-effects.md#current-d28) · [D62](decisions/04-effects.md#current-d62) ·
[D432](decisions/02-types.md#current-d432)

If a function calls another function whose effects are unhandled, check
the caller's effect list. By default, an undeclared ordinary transitive
effect produces a warning. You can suppress it with `#allow_transit`
or with `transit_effects = "off"` in `nova.toml`. In
`--strict-effects` mode, an undeclared transitive effect produces
`E_UNDECLARED_TRANSITIVE_EFFECT`. This check also applies to private
functions. The mode still applies the minimum rule for function slots;
at a fiber boundary a function slot also needs an explicit
`forbid Exclusive` (D493).
[D28](decisions/04-effects.md#current-d28) · [D62](decisions/04-effects.md#current-d62) ·
[D448](decisions/04-effects.md#current-d448)

If an unhandled typed failure can escape a function, its effect list
must account for `Fail[E]`. The same requirement applies to a
transitive failure. The compiler can infer the effect in a private
function. A marker effect is different: a closure gets its marker from
the compiler, and nobody declares it — neither its author nor a named
function that merely calls the marked value in sequence. The marker is
asked for only where the value can reach another fiber: when it is
passed into a slot that forbids the marker, and at a fiber boundary.
The suppression settings for ordinary transitive effects do not apply
to marker effects.
[D62](decisions/04-effects.md#current-d62) · [D85](decisions/04-effects.md#current-d85) ·
[D493](decisions/04-effects.md#current-d493)

## Safety at fiber boundaries

When a function value can run across a fiber boundary, its captures
must permit concurrent use. The boundary declares its requirements in
the function type. D493 defines the marker `Exclusive` for a captured
alias that requires exclusive access. The compiler derives the marker
itself when the closure is created: it looks at the capture types, and
marks the closure when a capture refers to mutable state of a type that
is not safe for concurrent use and has more than one holder. The author
does not write the marker, and creating such a closure is not an error.
If the compiler cannot establish the number of holders, the closure gets
the `Exclusive` marker all the same. The analysis does not follow
control flow.

A function value crosses a fiber boundary only when the row of the slot
it is read from explicitly forbids the marker with `forbid Exclusive`.
A slot row without that forbiddal does not prove that the value is free
of the marker, and the checker rejects the value. If the checker cannot
read the row, it also rejects the value. In a function effect row,
`forbid` guarantees the absence of the specified marker effects. Away
from a fiber boundary, a function slot still accepts any value whose
row contains the slot's effects, marker or not (D448). To restrict
ordinary effect operations while a block runs, use a `forbid` block.

The slot must forbid every marker effect, not only some of them. The
marker is a property of the value that the compiler resolves where the
value is used; it is not written into the function type, so calling a
marked closure in sequence away from a boundary is not an error.

A forbid is written without a comma before `forbid`: in a function
type's row, `fn() Net Time forbid Exclusive -> ServerResponse`. A forbid
belongs to the slot's declaration: a row written in full, or a bound on
a row variable, `[E forbid Exclusive]`. It is not written inside a type
argument at the place of use. A named function's own row carries no
forbid. A row variable instantiated by an argument carries the
argument's effects; a guarantee travels only through an explicit bound.
Several effects in a type argument are written with spaces:
`Handler[Net Time]`. Oracle has no switch for this: the marker path is the
only one (`NOVA_EXCLUSIVE` is gone).
Lock isolation also requires checked borrowing, retention and ownership
contracts. An effect row that forbids `Exclusive` does not prove that a
view of protected state stays within the lifetime of its guard. An erased
callable slot needs a declared, checked contract to accept a protected view
as a `#borrow` argument or receive ownership by valid `#transfer`.
These contracts are checked separately from effect rows. The guard used
for a protected field must come from the receiver’s associated `ro`
field of type `Mutex`. A borrowed
alias cannot escape in an effect payload.
A checked contract also carries the end of existing views when a wait
temporarily releases their associated `Mutex`. A reachable shallow copy
still holds its mutable aliases when a call claims to transfer ownership.
A protocol literal inherits consumption from its resolved transfer slot.
The implementation must preserve named-implementation cleanup on every outcome.

A `Chan[T]` select-send has the retention effect of `ChanTx.send` on
both ready and parked paths. A protected view cannot cross that boundary
when the retained copy could outlive its guard.
[D446](decisions/06-concurrency.md#current-d446) ·

Channel send arms use endpoints from a single channel family, as specified in [D94](decisions/06-concurrency.md#current-d94).

[D493](decisions/04-effects.md#current-d493) · [D63](decisions/04-effects.md#current-d63).
[Implementation status](concurrency.md).

## Suspension and blocking calls

Suspension does not add an effect to a function signature. Use an
ordinary call to invoke a function that can suspend. To require a
function body to avoid suspension, declare it with `#realtime fn`.
Use `#blocking fn` for blocking work that runs in the blocking pool.
[D62](decisions/04-effects.md#current-d62) · [D172](decisions/06-concurrency.md#current-d172)

## Default handlers

If an effect has a default factory declared with `#default_handler(X)`,
an operation can use that handler without an enclosing `with`. The
runtime creates the default handler on first use in a thread. An
explicit `with` installs the handler for its own scope. The default
handler leaves the effect declaration requirements in place.
[D431](decisions/04-effects.md#current-d431)

## Panic and supervision

A panic ends the current fiber's normal execution. Division by zero,
integer overflow, and array bounds errors can cause a panic. Panic
does not appear in the effect list. The runtime can report it at the
supervision boundary. Use `exit(code, msg)` to terminate the process.
[D13](decisions/08-runtime.md#current-d13) · [D416](decisions/06-concurrency.md#current-d416)

An installed `Supervisor` handler selects `Escalate` or `Stop` when a
registered child fails. With `Escalate`, the scope propagates the
failure and cancels its remaining children. With `Stop`, the remaining
children continue and the failure is retained. The `cancel:` argument
changes the result type of `supervised` to `Outcome[T]`.
[D416](decisions/06-concurrency.md#current-d416) ·
[D455](decisions/06-concurrency.md#current-d455) · [Concurrency](concurrency.md)

## Failure reports

The runtime writes a record for an unhandled failure or panic.
The record identifies the failure kind and message. It can include
the payload type, throw site, propagation trace and suppressed cleanup
failures. The default format is text. Set `NOVA_PANIC_FORMAT=json` for
a single JSON line with the `nova_failure` marker.
[D462](decisions/08-runtime.md#current-d462).

### Reading a failure from code

Use `suppressed()` to read cleanup failures attached to the current
failure. D463 specifies `report() -> FailureReport` for structured
access to the failure kind and `cause()` for the preceding failure. These two
functions are pending implementation in the checked Oracle version.
[D158](decisions/03-syntax.md#current-d158) · [D463](decisions/08-runtime.md#current-d463)

## Roles — `throw` / `Fail[E]` / handler

Use `throw err` to raise a failure. The expression has type
`never`. Control does not return to the `throw` site.

The `Fail[E]` effect lets a handler catch a failure of type `E`.
The handler completes the `with` block with a value through
`interrupt v` or propagates the failure through `throw`.
[D61](decisions/04-effects.md#current-d61)

## Returning and throwing failures

Use `?` to return the failure value from the enclosing function.
On success it extracts the value from `Result[T, E]` or `Option[T]`.
On failure it returns `Err(e)` or `None`. The enclosing function must
return a compatible wrapper. The `?` forms in `consume` initializers
and `defer` bodies follow their own rules.
[D85](decisions/04-effects.md#current-d85) · [D158](decisions/03-syntax.md#current-d158) ·
[D196](decisions/03-syntax.md#current-d196)

Use `!!` to extract a successful value or raise a failure. For
`Err(e)` it throws `e`. For `None` it throws `RuntimeNoneError`.
When the failure can leave an exported function, declare the matching
`Fail[E]`. A local handler can intercept the failure.
[D85](decisions/04-effects.md#current-d85) · [D28](decisions/04-effects.md#current-d28)

Use `??` for fallback. The right operand runs only for `None` or
`Err(e)`. It can provide a value, throw, or panic. If you need the
original error inside the fallback, use `match`. A `return` fallback
is allowed when neither the result type nor the operand falls under
the wrapper or generic restrictions in D86. A `return` fallback
runs the enclosing function's ordinary exit protocol.
[D86](decisions/04-effects.md#current-d86) · [D13](decisions/08-runtime.md#current-d13)

[Return-style tests](../spec_tests/conformance/d85_question_return.nv) ·
[Throw-style tests](../spec_tests/conformance/d85_bang_requires_fail_pos.nv) ·
[Fallback tests](../spec_tests/conformance/d86_coalesce_operator.nv).

## Public effect operations

Use Nova types in effect signatures. Represent failures with the
appropriate failure contract and optional values with `Option`. Keep
foreign handles, output parameters and error codes in the FFI layer
or the handler that calls it. An effect operation has no receiver
`@`. [D456](decisions/04-effects.md#current-d456)

User-defined generic effect declarations and generic effect operations
are currently rejected. The compiler reports
`E_EFFECT_GENERIC_UNSUPPORTED` or `E_EFFECT_OP_GENERIC_UNSUPPORTED`.
The built-in `Fail[E]` has its own support.
[D456](decisions/04-effects.md#current-d456)
