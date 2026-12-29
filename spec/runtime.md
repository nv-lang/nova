# Runtime semantics

> The English and Russian editions carry equal authority.

Under [D518](decisions/08-runtime.md#current-d518), a `#thread(main)` module variable belongs to the main thread. `#thread(local)` gives each OS thread a separate slot. Never carry its address across migration.
D184 requires an explicit initializer for both storage modes.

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
apply to discarded temporaries. The receiver of a consuming method
gets no automatic cleanup. For a must-consume type, transfer the receiver
itself or end ownership on every path. The standalone statement
`consume @` ends ownership without calling cleanup. It requires no
`unsafe` and is valid only in a consuming method in the module that
defines the type. This permission does not extend to closures or
handler operations. First discharge all nested resource obligations.
Afterwards the receiver and its fields are unavailable. The cleanup
method itself ends ownership of the receiver and still owes its fields.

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

If one action throws, the remaining actions still run (D161). For example,
if a scope registers A, B and C in that order and B throws, A still runs
after C and B. If the body succeeded, the first cleanup failure becomes
primary. If the body threw, its failure stays primary. After catching the
primary failure, call `suppressed()` to read the other failures in the order
they occurred. With only one failure the list is empty. A panic during
cleanup takes precedence over a thrown body failure (D314).

> **Nova Oracle limitation.** Text and JSON reports can list two suppressed failures
> in reverse order.

D189 removed `okdefer`, `errdefer` and `defer |result|`. Use
`defer(o ScopeOutcome) { … }` and match `Success`, `Failure(_)` and
`Panic(_)` inside the action. A resource can match the same outcome
in `@cleanup`.
[D314](decisions/03-syntax.md#current-d314)

In `consume x = expr { … }`, the result type of `expr` must implement
`Cleanup[E]` for some `E`. This applies to names and computed expressions,
including inside a fiber. Use a local binding for ordinary data.
[Transfer at launch](concurrency.md#transfer-at-launch) follows D503.
Initialization finishes before scope entry. Unwrap a `Result` or
`Option` before entering the scope. All branches of an `if` or `match`
must yield a compatible resource type. For a method chain, the type
of the final call's result determines eligibility.
[D196](decisions/03-syntax.md#current-d196) · [D503](decisions/06-concurrency.md#current-d503)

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

The resource method is `exit_timeout_ms()` and the application operation is `default_exit_timeout_ms()`. The innermost
active handler supplies the application setting. Exceeding the threshold
does not throw `CleanupTimeoutError` or stop cleanup. D188 R4 retains
the threshold selection from D192 and removes forced interruption.

> **Nova Oracle limitation.** An implicit call to `exit_timeout_ms()` can fail to
> link if there is no explicit call.

In `#realtime` the runtime skips threshold selection. The cleanup
method must be `#realtime` and cannot suspend.
[D188](decisions/03-syntax.md#current-d188) · D198

### Exit outcomes and suspended cleanup

Use `defer(o ScopeOutcome) { … }` when an action depends on how the scope
ends. The action runs on every exit that unwinds the scope (D162, D314).

| Exit | Outcome |
| --- | --- |
| Normal completion, `return`, `break`, `continue` or `?` returning `None` | `Success` |
| A throw, `interrupt` or `?` propagating `Err(e)` | `Failure` carrying the reason |
| Structural cancellation | `Failure` |
| Panic | `Panic` carrying the message |

A process exit through `exit` skips these actions. The Nova Oracle prelude
describes typed cancellation. In `Failure(err)`, test for that payload
with `if err is CancelError`. The payload representation remains under
review. The exit that started
unwinding determines the outcome. A cleanup failure after a successful
body becomes the primary failure. If both throw, the body failure is
primary and the cleanup failure is suppressed. A panic takes precedence
over a throw. If both panic, the body panic takes precedence (D314).

A `defer` action may suspend. Cancellation waits for cleanup to finish.
The action forbids `spawn`, `detach`, `supervised`, `parallel for` and
`interrupt`. A `return` can exit only a nested function. A `break` or
`continue` can target only a nested loop. Escaping failures require a
matching `Fail` effect. On a `Panic` outcome the resource must not throw
(D90, D158).

A `cleanup` method may also suspend, except under `#realtime`. It cannot
launch children, run parallel work or open a `supervised` scope
(D159, D191). D191 specifies `E_CLEANUP_FORBIDDEN_OPERATION`.

> **Nova Oracle limitation.** The compiler can accept `supervised` inside
> `@cleanup`.

A `Cleanup[Never]` binding adds no `Fail` requirement to the caller
(D194). Other operations in the caller keep their own effects.

A cleanup method may open a nested `consume` scope for another resource
(D197). Keep the outer cancellation mask in force. The inner cleanup uses
its own warning threshold. Restore the outer state on every exit, including
failure and panic. Nested cleanup failures join the failure chain.
Reentering cleanup for the same resource is forbidden. Exceeding 256
levels adds a depth error and unwinding continues.

Use `#cancel_safe` on a foreign function only if it can finish in bounded
time without external cancellation, tolerates repeated cleanup and makes
no assumptions about Nova's failure frames (D201). The attribute records
the author's guarantee. Calling an unmarked foreign function from cleanup
warrants `W_FFI_CANCEL_UNSAFE`. Ordinary Nova helpers need no such mark.

> **Nova Oracle limitation.** The warning covers direct calls by simple name in the
> current module. It does not cover imported foreign functions.

### Cleanup order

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

The program prints these lines.

```text
body
second cleanup
first cleanup
7
```

## Panic and process exit

An ordinary `assert(condition)` runs in both contract modes. For a
development check, use `#debug assert(condition)` (D81, D421).
It runs in `checked` mode and is omitted in `optimized` mode, the
release default. Keep required work outside the condition.
The old `debug_assert(condition)` spelling has been withdrawn.

`panic` and `assert` are available in every module. A failing
assertion raises a panic. Scope cleanup runs while panic unwinds.
[D13](decisions/08-runtime.md#current-d13) · [D314](decisions/03-syntax.md#current-d314)

`exit(code, msg)` writes a nonempty message to stderr and terminates
the process with the supplied code without unwinding the stack.
Perform required cleanup before calling it. The treatment of
`Application` finalizers remains
open.
[D13](decisions/08-runtime.md#current-d13) · D195

[Panic message preservation with `defer`](../spec_tests/conformance/standalone/p679_assert_message_survives_cleanup.nv).

### Returning from `main`

The body of `main` runs in an implicit `supervised` scope. After the
body returns, the runtime drains the root scope. Calling `exit(code, msg)`
bypasses this wait.
[D92](decisions/06-concurrency.md#current-d92)

> **Nova Oracle.** The worker pool stops when `main` returns after the root scope
> finishes. `runtime.shutdown()` neither stops nor restarts it. It reports
> `has no effect` from the main flow and `refused` from a worker fiber.

The static Detach permission governs launch sites. The scheduler and
LogAndDrop govern orphan execution and failures.

Detached fibers can keep working during the `NOVA_EXIT_GRACE_MS`
interval. The runtime requests cancellation of remaining fibers
when the interval expires and reports them on stderr. The default is
1000 ms. Zero disables waiting. After requesting cancellation, the
runtime waits up to the configured interval again, capped at 1000 ms.
The process can exit with the code from `main` while fibers remain.
The specification leaves the cancellation order unresolved.
[D50](decisions/06-concurrency.md#current-d50) · [D92](decisions/06-concurrency.md#current-d92) · D136

## Parameter modes and fields

An unmarked parameter has mode `ro`. Use `consume` to transfer ownership
and `mut` to change the value received.

- For a value type, the caller sees both field updates and assignment
  of a whole new value to the parameter.
- For a heap object, the caller sees changes to the object. Assigning
  another object to the parameter only rebinds the local name and
  triggers `W_MUT_HEAP_PARAM_REBIND`. To replace the caller's object,
  return the new object and assign it at the call site.

Representation determines the category. Primitives, `value` records,
sums and tuples are value types. Ordinary records and functions use
reference representations. A newtype inherits its underlying type's
category. A temporary heap object can be passed to `mut`. A value type
requires a mutable addressable location or the compiler reports
`E_MUT_ARG_NOT_MUTABLE`.

In a single call, the path of a value argument passed as `mut` must
not overlap another argument's path. The comparison erases indices.
Equal paths or a path that is a prefix of the other cause
`E_REF_ALIAS_OVERLAP`. Two `ro` arguments may refer to the same location.
When overloads differ only in `ro` versus `mut` mode, a mutable binding
favors the `mut` overload.
[D32](decisions/02-types.md#current-d32) · [D326](decisions/02-types.md#current-d326)

Read-only access to the contents prevents writes even to a `mut` field.
This includes parameters and receivers without `mut`. A local `ro r mut T`
allows changes to the contents while keeping the name fixed. A local
`mut r ro T` allows reassignment but keeps the contents read-only.
With mutable access, the field declaration determines what can change.

| Declaration | Replace the field | Change contents through the field |
| --- | --- | --- |
| `field T` or `mut field T` | Yes | Yes |
| `ro field T` | No | No |
| `field ro T` or `mut field ro T` | Yes | No |

Read-only access also prevents writes to nested fields and indexed
elements and calls to mutating methods. For pointers, distinguish
replacing the pointer from writing through it. A `*mut T` permits
writes to the target even when the pointer binding is read-only.
A `*T` permits only reads.
[D36](decisions/02-types.md#current-d36) → [D175](decisions/02-types.md#current-d175) ·
[D246](decisions/02-types.md#current-d246)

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

The program prints one line.

```text
150
```

### Local aliases

A named local cannot have reference type `ref T` or `ref mut T` for
value storage. Use the field path directly to change a field. Binding
a reference result to an ordinary local reads the value.
[D480](decisions/02-types.md#current-d480)

Write the parameter mode without `ref`. For a value type, the receiver
`@` and the result `-> @` denote a reference to the receiver. A method
with a `consume` receiver cannot return `@`. For a heap type `H`,
`ref H` is equivalent to `H`. This normalization precedes position checks.

A reference to value storage cannot appear in a field, sum variant
or type argument, including in a collection or `Option`. Closures,
handlers and fiber bodies cannot capture explicit references. The
address of borrowed storage can pass down a synchronous call chain
within its lifetime. It cannot escape through a return, capture or
field assignment. A value-type `mut` parameter has a separate capture
rule. It shares the caller's location when the compiler can prove
stability and preserve that location for the full lifetime of the capture.
[D326](decisions/02-types.md#current-d326) (borrowing and the `-> @` result)

## External calls

External functions have no body. `extern "nova"` binds a function to
the Nova runtime. `extern "C"` uses the C symbol name without a prefix.
Use a raw pointer `*T` or `*mut T` to pass an address. A reference
`ref T` is not an external parameter type.

Put `export` before `extern` to expose a declaration outside its module.
An explicit `unsafe` goes between the ABI string and `fn`. For a runtime
function named `foo`, `extern "nova" fn` selects `nova_fn_foo`.
For the retired spelling, see [External functions](#external-functions).

A raw pointer in a parameter or result, including `CStr`, makes an
external function implicitly unsafe. Call it inside `unsafe { }` to
avoid `E_UNSAFE_CALL_REQUIRES_WRAP`. This check also looks inside tuples
and fixed arrays. A signature containing only scalars or opaque handles
does not by itself require the wrapper. An unnecessary wrapper is an
error (`E_UNSAFE_UNUSED`, D424).

The following types are valid for `extern "C"` parameters and results.

- Integer types, `f32`, `f64`, `bool`, `char`, raw pointers and `CStr`.
- An `Option` of a raw pointer. A null pointer represents `None`.
- A `*extern "C" fn` pointer with a C-compatible signature.
- Nonempty tuples and `value` records with C-compatible fields.
  They pass by value as C structs. Field order and alignment must
  match. A `str` passes as a pointer and a length.

A result of `-> ()` means `void`. A parameter or aggregate element
cannot have type `()`. Managed heap records, closures with environments
and tagged sums are incompatible with this interface.

A C callback cannot use `*fn` or `*unsafe fn` without the C tag.
Neither calling convention converts implicitly to the other.
Casting a free Nova function to a `*extern "C" fn` pointer requires
a C-compatible signature, no captures and an empty effect row.
All effects, including `Fail`, are forbidden.
[D282](decisions/08-runtime.md#current-d282) · D353

For a C interface that accepts a pointer and a byte count, D294 specifies `s.as_ptr()` and `s.byte_len()`. A string or slice need not end in a zero byte.
Do not read past its length to look for one (D418).

> **Nova Oracle limitation.** Use `s.ptr()` and `s.byte_len()`.

For a C string, `s.to_cstr()` allocates a copy, appends a zero byte and
panics on an embedded zero. With a writable buffer and positive size,
`s.to_cstr(buf, size)` copies at most `size - 1` bytes and appends a zero.
This form can truncate the data and does not check for embedded zeros.

### Opaque handles and tuple results

Use `*()` for an opaque address (D214). It corresponds to C `void*`.
The built-in type `ptr` was removed. Use `Option[*()]` when the address
can be absent. For a known target type, `*T` permits reading and
`*mut T` also permits writing.

Declare `type SqHandle(*())` to distinguish a handle from a raw address
and from other handle types. Construct it with `SqHandle(raw)` and
extract the address with `h.0`. The wrapper preserves the pointer ABI.
It does not manage the lifetime of the external resource.

In `type Region[T](*())`, the type parameter distinguishes handles at
compile time. A parameter of type `Region[int]` cannot take a
`Region[str]`. The wrapped type must be independent of the parameter.
Use a generic record if the stored value itself has type `T`
(`E_GENERIC_NEWTYPE_INNER_USES_PARAM` for `type Wrap[T](T)`).

A function returning `(*(), int)` returns one struct by value. For
example, `ro (raw, code) = unsafe { p115_make_pair(42) }` unpacks the
address and integer from a runtime test function. Match the field order,
alignment and padding on the C side. The target ABI determines how
the struct is returned.

> **Nova Oracle limitation.** The compiler can accept `Region[str](raw)` as
> `Region[int]` directly or through an untyped variable. An explicit `Region[str]`
> annotation exposes the mismatch (`E7301`). Reading `.0` from a wrapper around
> `*int` can fail during C compilation even if it works for `*()`.

## Value placement and passing

A `value` record has value semantics (D228). Assigning it to a new
binding copies the fields. Updating a scalar field of the copy leaves
the original unchanged. A copied reference field still points to the
same data. A `mut` method on a record stored in a field or array element
updates that slot directly.

You may take the address of a local value record with `&v`. Bind the
record first. Taking the address of a record literal raises
`E_AMP_RECORD_LITERAL`. If the address escapes the frame, the compiler
promotes the storage to the heap. The `value` modifier alone does not
determine placement.

Placement depends on lifetime. A value that stays within its frame
lives on the stack regardless of size. A value that must outlive
its frame goes on the heap, for example when stored in a heap
object or captured by a longer-lived closure. A function can build
an aggregate result directly in the caller's buffer. Even a large
result can stay on the caller's stack if it stays within that frame.
[D473](decisions/08-runtime.md#current-d473) → [D488](decisions/02-types.md#current-d488)

A `ro` parameter, receiver or result is passed by copy up to and
including three machine words. Larger values use a pointer to the
caller’s storage. A `mut` parameter or receiver uses a pointer at
any size. [D32](decisions/02-types.md#current-d32) → [D488](decisions/02-types.md#current-d488)

For example, `str.bytes()` returns a `ro []u8` view. The data stays
in the string buffer. A non-escaping view descriptor fits on the
caller's stack without heap allocation, including when passed as
an argument or used in an intermediate expression.
[D488](decisions/02-types.md#current-d488)

A `#realtime` function cannot suspend and can call only `#realtime`
functions and primitives. Ordinary functions can call it. Adding
`nogc` also forbids managed heap allocation. [D172](decisions/06-concurrency.md#current-d172) · [D6](decisions/05-memory.md#current-d6)

> **Nova Oracle limitation.** A `region` block does not yet provide an exception to
> the allocation restriction.

When a `consume` value is boxed as a protocol value, the box takes
ownership. The original is consumed and the box carries the cleanup
obligation. D465 requires rejection of a borrowed box that could escape
(`E_CONSUME_PROTOCOL_BORROW`). A generic bound such as
`[T Write]` does not create a protocol box.

> **Nova Oracle limitation.** The compiler can miss this borrowing violation.

## Caller location

`caller_loc()` returns a read-only record of type `ro CallerLoc`.
Its `file` field holds the path supplied to the compiler and `line`
holds the line number of the expression. In a parameter default the
expression refers to the call site. To preserve that location through
wrappers, pass the record explicitly to the next function.

If a function has one `CallerLoc` parameter, diagnostics for `requires`,
`assert`, `#debug assert`, `panic` and `throw` default to that location.
Two such parameters cause `E_AMBIGUOUS_CALLER_LOC`. An `ensures` failure
points to the function whose result the postcondition checks.
Without a `CallerLoc` parameter, a contract reports its declaration
line. Diagnostic constructs take no location override argument.
The compiler creates one static record per file and line pair.
There is no runtime call to `caller_loc()`.

A message with a supplied location reports the call site first and
the actual check site last. [D468](decisions/08-runtime.md#current-d468)

> **Nova Oracle limitation.** Reports for `requires` and `assert` can omit the
> second location.

[Caller location test](../spec_tests/conformance/standalone/m280_e1_caller_loc_here.nv).

## External functions

Use `extern "nova" fn` for a function provided by the Nova runtime.
Use `extern "C" fn` to refer to a C symbol by its literal name.
Both declarations omit the body. The compiler rejects the former
spelling `external fn` with `E_EXTERNAL_FN_RETRACTED`.
[D82](decisions/08-runtime.md#current-d82) → [D282](decisions/08-runtime.md#current-d282)

The examples of the decisions of this chapter write a named argument of an attribute as `name: value` ([D524](decisions/03-syntax.md#current-d524)); the Oracle refuses the former spelling with `=`.
