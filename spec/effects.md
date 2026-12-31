# Effects

> The English and Russian editions carry equal authority.

Under D493, `MainThread` requires the main thread. Forbidding `SameThread` also excludes `MainThread`. Joint access requires proof of equal owners. Declare direct call requirements up to the boundary that satisfies them.

## Declaring and handling effects

An effect declares operations. A handler provides their implementation.
Use an effect if the caller must be able to choose the implementation
with `with`. Use a protocol if the operations belong to the value's
type. An effect type declares operation signatures and has no fields.
A handler can capture the state it needs. [D61](decisions/04-effects.md#current-d61) · [D62](decisions/04-effects.md#current-d62)

Separate effect names with spaces, as in `Counter Io` (D3). Suspension,
mutation and parallel execution do not require built-in effects named
`Async`, `Mut` or `Par` (D2). Use `mut` for a writable parameter and
`unsafe { … }` to authorize unsafe operations locally.

For D11 and D18, follow the declaration syntax of D459. Write
`fn read() -> int` in the effect declaration and `read() -> int => 42`
in the handler literal.

> **Nova Oracle limitation.** The compiler can accept an operation declaration
> without the required `fn`.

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

The program prints one line.

```text
42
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

The program prints these lines.

```text
count: 42
unavailable
```

A handler literal contains only operation methods. To keep state, capture
a local variable or a factory parameter. To inspect the state after
`with`, store it in a record whose `@as_handler` method returns a handler
that accesses the record fields.
A literal of a generic effect is instantiated by the type arguments written
in it: in `effect Fail[int] { fail(e) -> never { interrupt e } }` the
parameter `e` is an `int`, wherever the literal is later installed.
State is local to a fiber by default. When children inherit a handler,
ensure thread-safe access to shared state.

In `Effect[E, IRT]`, `IRT` is the type of the value supplied to
`interrupt`. It must be compatible with the result of `with`.
`Effect[E]` means `Effect[E, never]` and forbids `interrupt`.
For a literal, the compiler infers the least common supertype of the
interrupt values. It rejects incompatible values.
Each interrupt value must be compatible with `IRT`. Inference applies
to inline literals and local functions. A public function returning
a handler that can interrupt must specify `IRT` in its signature.
A factory returning an interrupting handler as `Effect[E]` triggers `E_EFFECT_NEVER_INTERRUPTS`. An exit incompatible with the `with` result triggers `E_INTERRUPT_WITH_TYPE`. D68 · D87
`interrupt` belongs to a handler operation: a method of a handler literal,
or the lambda a `with` installs. Anywhere else -- an ordinary function, a
method, a closure of its own, a module-level binding -- it is refused with
`E_INTERRUPT_OUTSIDE_HANDLER`. D61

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

Reading the clock with `Monotonic.now()` invokes `Time.now_monotonic()`.
Constructing a timestamp from a number of nanoseconds uses
`fn gen[Ints] @to_monotonic_nanos() -> Monotonic`. This conversion
requires no `Time` or `Fail` handler.

Process operations are described in [D453](decisions/04-effects.md#current-d453)
and [D492](decisions/04-effects.md#current-d492).
`Detach` is a static permission for direct and transitive orphan launches.
Ordinary functions declare it in their effect row, and a test root grants it.
`forbid Detach` overrides that permission. The scheduler determines execution.
[D50](decisions/06-concurrency.md#current-d50)

Use `OpenOptions.new().read(true).regular(true).no_follow_final(true).open(path)` for a protected File.
Only both flags together enable stdin. With read-only access on Linux, regular alone follows final links to regular files. No-follow alone also admits directories for metadata. Checked opens never wait for a FIFO writer. Trust parent directories.
`Ports.stdin` transfers its current offset or returns a RejectedFile with the original file. Call `rejected.into_file()` once to consume the rejection and retrieve that file. Close it under its original provider.
The launch checks compatibility. Reuse the command with fresh resources.
Custom `Fs` and `Proc` handlers must implement the new operations in D492.
Existing calls to `cmd.start()` remain valid.

On Windows, `Command.start()` with `Tree.Group` requires Job Object membership before any child code runs. If the OS cannot provide it, the call fails before the program runs. This also covers a grandchild created immediately at startup.

A handler value other than a lambda or a literal must have the type
`Effect[E]` or `Effect[E, IRT]`. A function bound before the `with` block, as
in `ro h = fn(e int) -> never { … }`, is not a handler: write a handler
literal `effect E { … }` and pass it as `Effect[E]`. The checker rejects
every other handler value before code generation
(`E_HANDLER_VALUE_TYPE`) ([D523](decisions/04-effects.md#current-d523)).
Each `with` install keeps its own link fields, so one `Effect[Fail]` value
shared by two fibers works in both.

A bare `with Fail` takes its payload type from the first `throw` or `!!`
in source order that reaches it. For `Option[int]`, `!!` contributes
`RuntimeNoneError`. For `Result[int, str]`, it contributes `str`.
Mixing these types under one bare header gives `E_THROW_TYPE_MISMATCH`.
Handle one case with `match` or install separate handlers.
 A handler of another instantiation is rejected
(`E_HANDLER_EFFECT_MISMATCH`), and one that reads a payload neither
`throw` nor `!!` identified with `E_HANDLER_PAYLOAD_UNTYPED`. A failure that comes
from a called function is not judged under a bare header
([D523, §2a](decisions/04-effects.md#current-d523)).
The capture rule of D441 is also judged where a handler passed as `Effect[E]` is
installed by the callee; the block that owns the rule is
[D446](decisions/06-concurrency.md#current-d446).
A handler literal bound before the block is judged for capture exactly like one
written at the block.



The handler must be for the effect the `with` names, in the same
instantiation. A literal or an `Effect[E]` value of another effect, or of
another instantiation (`effect Fail[str] { … }` under `with Fail[int]`), is
`E_HANDLER_EFFECT_MISMATCH`. A lambda is the one operation of the effect and
its parameters are that operation's: an effect with another number of
operations, another parameter count, or a parameter of another declared type
is `E_HANDLER_LAMBDA_SIGNATURE`; since 2026-12-25 so is another declared
return type (the rule of a literal's operation; an untyped lambda is not
judged by it). Type aliases are spelled wherever a handler
is judged: `type H alias Effect[E, IRT]` is `Effect[E, IRT]`, and `Fail[MyInt]`
with `MyInt alias int` interrupts with an `int`.

Under a `with Fail[E]` header a `throw` is judged by every payload that may take
it: the type of each header in force and the `Fail[E]` of the function's effect
row (D65, rule 2); one that fits none is `E_THROW_TYPE_MISMATCH`:
`with Fail[str] = … { throw 7; 0 }` in a function whose row names no `Fail[E]`.
A value of the row's type, or of an outer header's, passes through the other
header.

## Effects in function types

A closed function type lists the allowed ordinary effects. A compatible
function can use any subset of that list. For example, `fn() Db -> int`
accepts a pure function or a function that uses `Db`. A function that
uses `Clock` exceeds that upper bound. An empty closed row admits only
pure functions. Calls through the slot use the row in its type. Use
`forbid` to restrict which effects may run in a block.
[D448](decisions/04-effects.md#current-d448) · [D63](decisions/04-effects.md#current-d63)

### Restricting effects

In `forbid X { … }`, the compiler rejects a direct call to
`X.op(…)` and a call to a function whose signature lists `X`.
[D62](decisions/04-effects.md#current-d62) governs those signatures.
The default of a record field is evaluated at the place of construction, so its
effects are required there. Under `--strict-effects` an undeclared one is
`E_UNDECLARED_TRANSITIVE_EFFECT` ([D521](decisions/02-types.md#current-d521)).
The same holds for a literal with no explicit field, `Cfg {}`; when no record
type is in view, the effects are those of the call `Name() {}` it stands for.
Several effects in the block are separated
by spaces, as in a function type's effect row; a comma is not a separator. It also rejects installing a handler
for `X` in the block. If execution reaches a forbidden operation,
the runtime stops it.

The file attribute `#forbid Net Fs` forbids the listed effects in the
file. Separate effect names with spaces in both the block and the attribute.
[D63](decisions/04-effects.md#current-d63) (lexical effect restriction) ·
[Runtime restriction test](../spec_tests/conformance/standalone/r1916_forbid_runtime_barrier.nv).

Function values retain their effects by default. Explicit erasure with
`erase[E]` captures the current handlers and produces a task of type
`fn() -> ()`. The caller must keep the handlers valid until the task
finishes. D12 specifies `EffectSet` and `DynFn` for effects known only at
runtime. Handlers cannot cross process boundaries.
D12

> **Nova Oracle limitation.** The compiler may not resolve `erase` without an
> import.

## Declaring direct and transitive effects

If an exported function calls an effect operation directly, declare
that effect in its signature. For a private function, the compiler can
infer direct effects from the body. The compiler counts the effects of
an inserted `@cleanup` call as direct effects of the function that
owns the resource. If the cleanup can fail, the signature must account
for the corresponding `Fail[E]`. Automatic cleanup of `consume`
parameters and consume-scope result bindings requires an effect-free
`@cleanup`. [Cleanup conditions](runtime.md#memory-and-resource-ownership)
[D28](decisions/04-effects.md#current-d28) · [D62](decisions/04-effects.md#current-d62) ·
[D432](decisions/02-types.md#current-d432)
The statement `consume @` adds no effects. Explicit release calls retain their own effects.

If a function calls another function whose effects are unhandled, check
the caller's effect list. By default, an undeclared ordinary transitive
effect produces a warning. You can suppress it with `#allow_transit`
or with `transit_effects = "off"` in `nova.toml`. In
`--strict-effects` mode, an undeclared transitive effect produces
`E_UNDECLARED_TRANSITIVE_EFFECT`. This check also applies to private
functions. The upper bound for function slots applies in both modes.
At a fiber boundary [D493](decisions/04-effects.md#current-d493) separately checks owner compatibility and
marker exclusions, such as `forbid Exclusive SameThread`.
[D28](decisions/04-effects.md#current-d28) · [D62](decisions/04-effects.md#current-d62) ·
[D448](decisions/04-effects.md#current-d448)

An ordinary effect inferred for a private function remains visible through
calls, including chains of private wrappers with inferred rows. If the
caller neither declares nor handles that effect at the call site, an
exported function is rejected in both modes. A private function or
`main` warns by default and is rejected before C generation in strict
mode. Explicitly declared callee effects follow the general rule above.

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
If the analysis cannot prove that the marker is absent, an `Undecided`
result causes rejection at the transfer boundary. `Undecided` does
not assign `Exclusive` by itself. The analysis does not follow control flow.

A function value crosses a fiber boundary only when the row of the slot
it is read from explicitly forbids every marker effect. For `Exclusive`,
write `forbid Exclusive`.
A slot row without that forbiddal does not prove that the value is free
of the marker, and the checker rejects the value. If the checker cannot
read the row, it also rejects the value. In a function effect row,
`forbid` guarantees the absence of the specified marker effects. Away
from a fiber boundary, a function slot still accepts any value whose
row contains the slot's effects, marker or not (D448). To restrict
ordinary effect operations while a block runs, use a `forbid` block.

**Exclusive resource access.** The compiler tracks the
resources used by an `Exclusive` call separately from its effect row.
A sequential wrapper need not declare the marker. Its calls still carry
the requirements of the operations it performs, including methods,
invoked callbacks and the handlers active when an operation runs.
Handler captures are checked independently.

An `extern` with `Exclusive` may have one trusted access contract.
`#exclusive_use(conn)` or `#exclusive_use(src, dst)` lists all protected
formal parameters without duplicates. `#exclusive_fresh(db)` also
guarantees that every valid result is a fresh independent resource.
Creation requires a single result and permits an empty list
(`#exclusive_fresh()`). The binding author must ensure the list is
complete, guarantee freshness, prevent hidden retention and check success
before use. Neither attribute establishes thread ownership.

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

The independent marker `SameThread` requires the same OS thread. Write
it without arguments in an effect row or a prohibition. The compiler
infers the owner separately and preserves it through calls, captures,
storage and returns. A matching type or effect row cannot establish
that two owners are the same. A local call on the proven owner is legal.

Each prohibition applies independently when storing a value. A slot
that forbids only `Exclusive` can accept a value carrying only `SameThread`.
Crossing a boundary without an owner guarantee requires proof that both
markers are absent, for example `[E forbid Exclusive SameThread]`.

`SameThread` alone does not select the main thread. An `extern`
with this marker, no resource and no other proven source requires the main
thread. The entry point `main` establishes that context.

An `extern` with `SameThread` may carry one trusted FFI contract.

* `#thread(create, main)` requires proof of the main thread before the call.
  `#thread(create, same)` requires an already pinned context. In either
  case the sole result is a new resource owned by the calling thread.
* `#thread(use, handle)` names the formal resource parameter. Its established
  owner must match the calling thread, including during cleanup.

The compiler checks the declaration and every transfer path. The binding
author must verify that the C body honours the contract. Ordinary data
remains unrestricted. A type, `consume`, an effect, a cast or a pointer
wrapper cannot establish the owner of an opaque result. Returning an
existing resource preserves its owner. An operation requiring an owner
rejects unknown or ambiguous provenance.

A forbid is written without a comma before `forbid`: in a function
type's row, `fn() Net Time forbid Exclusive -> ServerResponse`. A forbid
belongs to the slot's declaration: a row written in full, or a bound on
a row variable, `[E forbid Exclusive]`. It is not written inside a type
argument at the place of use. A named function's own row carries no
forbid. A row variable instantiated by an argument carries the
argument's effects; a guarantee travels only through an explicit bound.
Several effects in a type argument are written with spaces:
`Handler[Net Time]`. Marker checking applies in every build.

The instantiated row is the caller's obligation wherever the argument's
static type determines it. A parameter typed by a wrapper over a function
type (`Handler[Db]`) and a parameter constrained by a protocol with a row
variable (`gen[Routes[E]]`) are judged like a function value: the row is
read from the declared result of a call, from a name bound to it, or from
the caller's own input. A method called through a value reads the row
variable of the receiver's own type instantiated by the receiver's type
arguments. A caller that cannot be read statically — a closure literal, a
name without a declared type, an overload set — is left unchecked. A function
value reached as a record field, as the declared result of a call, or through
a name bound from either carries every row known about it: what its type
declares and what the value written into a visible literal is known to do. A
bare slot behind a parameter stays opaque
([D530](decisions/04-effects.md#current-d530)).

Lock isolation requires a checked contract when a call accepts a
protected view or takes ownership. The effect row is checked separately.
A protected view cannot escape in an effect payload.
Access requires a live guard even after a successful lock attempt.
[Mutex lock isolation](concurrency.md#mutex-lock-isolation) ·
[D446](decisions/06-concurrency.md#current-d446) ·
[D493](decisions/04-effects.md#current-d493) · [D63](decisions/04-effects.md#current-d63).

The selected handler operation carries its own thread and exclusivity
requirements to the invocation. `forbid SameThread` also forbids
`MainThread`. Forbidding `MainThread` allows `SameThread` alone.
`Exclusive` is checked independently. Placement and capture checks still apply.

Send and receive arms of one `select` use the same endpoint family.
[D94](decisions/06-concurrency.md#current-d94)

## Suspension and blocking calls

Suspension does not add an effect to a function signature. Use an
ordinary call to invoke a function that can suspend. To require a
function body to avoid suspension, declare it with `#realtime fn`.
Use `#thread(pool) fn` for blocking work that runs in the blocking pool.
[D62](decisions/04-effects.md#current-d62) · [D172](decisions/06-concurrency.md#current-d172)

## Handler contracts

An effect or protocol can declare a pure state projection with `#pure`
and a property of that projection with `axiom`. An axiom parameter can
omit its type, name a concrete type or use an effect type parameter.
When binding an effect with axioms, write `with #verify` to request
verification or `with #trusted` to assume the axioms without proof.
Omitting the choice is a compile error. D120 limits V1 to static
properties. Acceptance of `#verify` alone proves neither handler
correctness nor properties of state transitions.
D115 · D120

## Default handlers

Declare the handler factory as a function with no parameters and a
result of type `Effect[X]`. The `#default_handler` attribute infers the
effect from the result type. Use `#default_handler(X)` to name it explicitly.

An explicit `with` installs the handler for its scope and restores the
previous state on exit. If no handler is
active when an operation is called, the runtime uses the default handler
when the effect has a factory. A default handler with no captures is a
single static constant for the program. A default handler with captures
is created on first use in a thread and reused in that thread. If neither an active handler nor
a factory is available, the call panics. Effect declaration requirements
apply with default handlers.
[D431](decisions/04-effects.md#current-d431) ·
D474

An effect can have at most one default factory. Factory dependencies
must be acyclic. Duplicate factories and cycles are compile errors.
[D431](decisions/04-effects.md#current-d431)

> **Nova Oracle limitation.** The compiler may miss a cycle between two factories.

While creating the handler, the factory must run without suspension.
This applies to direct and transitive calls before the factory returns
the handler. The compiler reports such calls with
`E_DEFAULT_HANDLER_SUSPEND`. Operation bodies run when the operation
is called. They may suspend under the ordinary rules.

[D431](decisions/04-effects.md#current-d431)

> **Nova Oracle limitation.** In a factory, the compiler can reject
> `Time.sleep(1.to_millis())` but miss the same violation in
> `1.to_millis().sleep()`.

## Application lifecycle handler

A nested `with Application = …` scope installs its own handler. Its
finalizer list and warning threshold for slow cleanup are independent of
the outer handler's. Outside `#realtime`, at scope entry the runtime
saves the resource threshold, falling back to the active `Application`
setting and then to 5000 ms. The threshold applies only during cleanup.
At the first suspension point after the threshold is exceeded, the
runtime warns once on stderr. Cleanup continues.

`Application.register_finalizer` registers an action with
the active handler. On scope exit, its actions run in reverse registration
order. A child fiber inherits the handler active at launch. While the
child uses that handler, it registers actions in the same list.
D195 ·
[D188](decisions/03-syntax.md#current-d188) ·
[Fiber boundaries](concurrency.md#fiber-boundaries)

> **Nova Oracle limitation.** A child fiber can read settings from the active
> `Application` handler but lose a finalizer registered through it.

> **Nova Oracle.** Calling `exit(code, msg)` inside `with Application` can terminate
> the process without running the registered finalizer.

The inherited `Application` handler remains available to the child
after the parent leaves the binding scope.
D195

## Observing cleanup

`ResourceTrace` observes a resource scope. By default it does nothing.
On entry, `on_resource_enter` receives the resource type label. After
cleanup, `on_resource_exit` receives the label, the scope outcome,
the cleanup duration in milliseconds and `overrun`. This flag is true
when cleanup took longer than the warning threshold. Both operations
must return `()` and may neither throw nor suspend.
D185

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
access to the failure kind and `cause()` for the preceding failure. [D158](decisions/03-syntax.md#current-d158) · [D463](decisions/08-runtime.md#current-d463)

> **Nova Oracle limitation.** The compiler does not yet provide `report()` or
> `cause()`.

### Multiple failures

When cleanup fails during propagation, `MultiError` keeps the first
failure as `primary()`. Inspect later failures with `suppressed()`.
D193 specifies `any` for the primary failure, `[]any` for suppressed
failures and `Iter[any]` for `walk()`.
The `walk()` order is primary first, then suppressed failures from
most recent to oldest. `find_first_panic()` returns the first panic
message as an option. `fmt_chain()` must include the suppressed failures
in the formatted chain (D193).

Composition skips a new entry if it is identical to the primary
failure or an existing suppressed failure. Do not append directly to the suppressed list.
It holds at most 256 entries. On truncation, `MultiErrorTruncated`
records the depth and subsequent additions are ignored.

See also
[panic precedence during cleanup](runtime.md#exit-outcomes-and-suspended-cleanup).

> **Nova Oracle limitation.** Failures are strings and `walk()` returns an array.
> `fmt_chain()` may show only the primary error. At the limit the runtime stops
> adding errors without marking truncation.

## Roles — `throw` / `Fail[E]` / handler

Use `throw err` to raise a failure. The expression has type
`never`. Control does not return to the `throw` site.

The `Fail[E]` effect lets a handler catch a failure of type `E`.
The handler completes the `with` block with a value through
`interrupt v` or propagates the failure through `throw`.
[D61](decisions/04-effects.md#current-d61)

A typed `throw` preserves the value and its type (D118). The binding in
a matching `Fail[E]` handler has type `E`. You can read its fields or
match its variants. Rethrowing that value skips the current handler
and preserves the payload for the next one.

In an inline handler, use `interrupt ()` for a unit result. A path that
never returns, such as `throw`, is also valid. Nova Oracle reports
`E_FAIL_HANDLER_RETURN` for fallthrough or an explicit `return`.

Within the current fiber boundary, the runtime first looks for the nearest
`Fail[E]` handler with an exact type match. If there is none, it uses
the nearest catch-all handler, written `Fail` or `Fail[any]`. If no
handler matches in a child, the failure enters [supervision](concurrency.md).
An unhandled failure at the outermost boundary panics. A `throw` inside
a handler continues lookup in the enclosing handlers.
D65

> **Nova Oracle limitation.** An inner catch-all `Fail` handler can take precedence
> over an outer handler with an exact type match.

## Returning and throwing failures

Use `?` to return the failure value from the enclosing function.
On success it extracts the value from `Result[T, E]` or `Option[T]`.
On failure it returns `Err(e)` or `None`. The enclosing function must
return a compatible wrapper. The return type determines whether `?` is valid.
For example, a function returning `Option[U]` can use `?` on an option
even if it declares `Fail`. Outside either wrapper, ordinary propagation
with `?` is an error (`E_TRY_IN_FAIL_FN`). Convert incompatible errors
explicitly with `map_err`. There is no automatic `From` conversion.

In `consume x = expr? { … }`, `?` unwraps the initializer for the binding.
In a `Fail` context it throws on failure. Inside `defer`, use `?` only
when the enclosing function declares the matching `Fail[E]` or a
surrounding `with Fail` handles it.
[D85](decisions/04-effects.md#current-d85) · [D158](decisions/03-syntax.md#current-d158) ·
[D196](decisions/03-syntax.md#current-d196)

Use `!!` to extract a successful value or raise a failure. For
`Err(e)` it throws `e`. For `None` it throws `RuntimeNoneError`.
When the failure can leave an exported function, declare the matching
`Fail[E]`. A local handler can intercept the failure.
Omitting the required declaration gives `E_BANG_REQUIRES_FAIL`.
For a private function the compiler can infer the effect.

The built-in types `Option` and `Result` have no `unwrap()` method. Use
`match` to handle the cases locally, `?` to return early or `!!` to raise
a failure. A user-defined type can declare its own `unwrap()` method.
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

The examples of the decisions of this chapter write a named argument of an attribute as `name: value` ([D524](decisions/03-syntax.md#current-d524)); the Oracle refuses the former spelling with `=`.

### Function effect bounds (D448, D493, D497, D530)

A closed function slot bounds the effects of the
supplied value from above. A pure value fits a Db slot, and a Db value
does not fit a pure slot. A fresh row variable in a function type binds
the remaining effects. Multiple constraints on a shared inferred row
are combined. Under D493, an explicit row bound `[E forbid X]`
rejects a supplied function with statically known `X` (for example,
`[E forbid Db]` rejects a function with `Db`), even when the row
is written explicitly or appears in a callable type argument. This bound
and the D448 upper bound are separate requirements. The D63 lexical block
still checks execution in its scope. Fiber marker checks still use D493.
Static function packs
expose their union as `funcs.effects`, which can be carried by a result. The
declared result of the selected call substitutes a row parameter when an
explicit row argument or the static argument type fixes it unambiguously.
A wrapper thus preserves the row of a table built from a static pack,
including through further calls. An unknown row is distinct from an empty
row. The factory body supplies no row information.

[D530](decisions/04-effects.md#current-d530)
