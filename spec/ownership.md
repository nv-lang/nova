# Ownership and borrowing

> The English and Russian editions carry equal authority.

A `#thread(same)` type binds each new instance to its creating thread. Transferring ownership preserves that binding.

[Specification contents](nova-spec.md)

Choose how a function receives a value and whether it can change or keep it. See [Runtime semantics](runtime.md) for cleanup on scope exit.

## Parameter passing

Declare a read-only parameter as `x T`, a mutable one as `mut x T`
and an ownership transfer as `consume x T`. Call all three as `f(x)`.
Do not write `ref` on a parameter or an argument. Passing ownership
prevents subsequent use of the moved value.

For overloads that differ only by mode, a mutable binding prefers
`mut` over the read-only form. A `consume` overload takes precedence
for an owned temporary or a named `consume` binding. Ordinary `ro` and
`mut` bindings do not select it. A tie between the best candidates
makes the call ambiguous (D84). D84 notes an implementation limit
for `mut` overloads on primitives and `value` records. It does not
apply to a single function with a `mut` parameter.

A stack argument to `mut` needs an addressable mutable location.
A temporary stack value raises `E_MUT_ARG_NOT_MUTABLE`.

Two read-only arguments may share storage. For value arguments, if
one parameter is `mut`, overlapping paths in the same call raise
`E_REF_ALIAS_OVERLAP`. The check compares paths from the same local.
Identical paths overlap, as do a path and its prefix. Different fields
and distinct integer literal indices are disjoint. Dynamic indices
may coincide. This check does not guarantee independent storage
behind different pointers or slices.

**Mutation through a `mut` parameter.** For a stack value,
assignment to the parameter changes the value in the caller's
storage. For a heap value, the caller observes mutations to the
object. Assignment to the parameter in this case changes only
the local binding. The compiler reports `W_MUT_HEAP_PARAM_REBIND`.

A closure, handler or fiber body that captures a value-type `mut`
parameter shares the caller's original location. The compiler must
prove that location stable for all uses and extend its lifetime when
needed, including through forwarded arguments and captures returned
in a field. Keeping the owner alive does not establish that a field
or element remains stable. If the proof fails, compilation stops
before C generation. Capturing a heap-type parameter still leaves
its rebinding local.

You can pass a temporary with a heap representation as a `mut`
argument. This includes records without `value`, newtypes over
heap types, and function values. Primitives, `value` records,
sums, and tuples have stack representations.
[D326](decisions/02-types.md#current-d326)

### Access through a raw pointer

A typed pointer is non-null. Use `Option[*T]` for a nullable C pointer.
`*T` permits reading and `*mut T` also permits writing. Changing the
pointer binding cannot grant write access to the target. An explicit
`*ro T` raises `E_REDUNDANT_POINTER_RO`.

> **Nova Oracle limitation.** Reading a `*int` field through `@p.read()` or
> `v.p.read()` can incorrectly require a `mut` receiver or parameter.

Use `p.read()` for a pointer operation and `p*.read()` for a method
of the target. Access fields as `p*.x`. Write one star per level,
as in `pp**.x`, with the stars and dot together. Neither `p*` nor
`*p` is a standalone dereference. A field write or mutating method
on the target requires a writable pointer.
[D483](decisions/02-types.md#current-d483)

Auto-deref `p.x` on a pointer is removed (D483): the compiler reports
`E_POINTER_AUTODEREF_REMOVED` and names `p*.x` as the replacement.
`p.read().x` — read the whole value first, then its field — stays legal;
`p*.x` is the canonical spelling.

For initialized storage, `p.read()` and `p.write(v)` follow the pointer
mode. Use `unsafe` for operations on `*uninit T` and for pointer
arithmetic. Use `read_at(i)` and `write_at(i, v)` for indexed access.
Raw pointers do not support `p[i]`.

### Pointer distance and range copying

Inside `unsafe`, `p.offset(n)` moves by `n` elements and preserves the
pointer type. For pointers into the same array, `p.offset_from(q)`
returns the signed distance from `q` to `p` in elements. Pointer addition,
subtraction and ordering operators are invalid. For
`E_POINTER_DIST_RENAMED`, replace `p.dist(q)` with `p.offset_from(q)`.

Bulk operations require `unsafe`. The destination must be writable.
`dst.copy_from(src, count)` and `src.copy_to(dst, count)` permit overlap.
Their `_nonoverlapping` variants require disjoint ranges. Counts are in
elements. The example prints `2`, then `20`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_pointer_bulk_example.nv -->

```nova
module standalone.spec_pointer_bulk_example

fn main() Io -> () {
    mut values []int = [10, 20, 30]
    unsafe {
        ro start = values.ptr()
        println(start.offset(2).offset_from(start))
        start.copy_from(start.offset(1), 2)
    }
    println(values[0])
}
```

The program prints these lines.

```text
2
20
```

`zero_elements(count)` clears the representation of the elements.
Ensure it represents valid values before reading them. On `*mut u8`,
`fill_bytes(value, count)` repeats a byte. On `*u8`,
`compare_bytes(other, count)` compares unsigned bytes lexicographically
and returns exactly `-1`, `0` or `1`. Both byte methods count bytes.

The count has type `int`. A zero count accesses no memory.
For that count, `compare_bytes` returns `0`.
A negative count or a byte size exceeding `size_t` triggers a panic
before access. For positive counts provide valid read and write ranges.

### Ownership through pointers

| Operation | Effect |
|---|---|
| `read()`, `write(v)` | Copy an ordinary, non-linear value. |
| `write_consume(v)` | Transfer ownership into storage. |
| `read_consume()` | Move the stored value out. |
| `view(f)` | Lend the element to the callback without moving it. |

Moving a linear value out leaves the slot empty. Write a value before
the next move out. The compiler does not check for repeated moves
from the slot. For an ordinary type, `read_consume()` copies the value.
`view(f)` returns the result of `f`.

The same rules apply to the indexed forms with suffix `_at` and
an initial index argument. They also apply inside `unsafe`.
[D216](decisions/02-types.md#current-d216)

### Reference types

Use `ref T` for read access to a location and `ref mut T` for write
access. A reference cannot be redirected. Explicit `ro ref T` and
`ref ro T` are redundant (`E_REDUNDANT_REF_RO`). For a heap type `H`,
`ref H` normalizes to `H` before position checks.

A reference result must designate storage that outlives the call.
This includes caller storage passed through a `mut` parameter, a
surviving receiver or its field, and a surviving location addressed
by a pointer argument. A local variable cannot supply that storage.
A read-only parameter may be a local copy. Its name alone cannot
justify returning a reference. A generic function follows the same
lifetime rule. Returning a reference to storage that dies on return
is an escape error (`E_REF_ESCAPE`).

Binding the result to an ordinary local reads the value. A reference
to value storage cannot be the declared type of a named local, field,
sum payload, collection element, parameter or type argument.
[D326](decisions/02-types.md#current-d326) · [D480](decisions/02-types.md#current-d480) (reference syntax and return types)

At an `extern` boundary, use `*T` or `*mut T` for addresses.
Reference types are invalid there.

> **Nova Oracle limitation.** The compiler can accept a reference to a local
> variable as a return value. It can also accept `ref ro T` and report
> `E_REF_TYPE_POSITION` for `ro ref T`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_reference_return_example.nv -->

```nova
module standalone.spec_reference_return_example

fn read_ref[T](mut value T) -> ref T => value

fn main() Io -> () {
    mut n = 7
    ro value = read_ref(n)
    println(value)
}
```

The program prints one line.

```text
7
```

[Executable example](../spec_tests/conformance/standalone/spec_reference_return_example.nv).

### Field mutability

A read-only view blocks field assignment, indexed writes and mutating
calls throughout nested fields. Even a `mut` field needs a writable
view of its container. A local `ro r mut T` fixes the binding and
permits mutation. With `mut r ro T` the binding can change but its
contents are read-only.

With writable access, `ro field T` forbids both replacement and mutation
through the field. A `field ro T` can be replaced but its contents
remain read-only. At each pointer, the pointer type determines access
to its target. A frozen pointer field can still point to writable
storage through `*mut T` (D175, D246).
[Field rules](runtime.md).

> **Nova Oracle limitation.** The compiler may allow `o.inner.n = 4` even when
> `inner ro Inner` forbids that write.

## Value placement and passing

A value that stays within the frame that creates it lives on the stack
regardless of size. If it must outlive the frame, for example because a
longer-lived closure captures it, it lives on the heap. A function can
build an aggregate result directly in the caller's buffer. Even a large
buffer can stay on the caller's stack if the result stays in that frame.

Size determines how a read-only value is passed. A parameter `x T`,
a `ro @` receiver and a `-> ro T` result are copied up to and including
three machine words (24 bytes on a 64-bit platform). Larger values use
a pointer to the caller's storage. A `mut x T` parameter and a `mut @`
receiver use a pointer at any size. Indirect read-only passing does not
grant write access.
[D175](decisions/02-types.md#current-d175) ·
[D32](decisions/02-types.md#current-d32) → [D488](decisions/02-types.md#current-d488) ·
[D473](decisions/08-runtime.md#current-d473) → [D488](decisions/02-types.md#current-d488)

When a `value` record permits copying, copying it copies its fields.
If a field refers to a heap object, both copies still refer to that
object. Copying the `ro []u8` descriptor returned by `str.bytes()`
leaves the bytes in the string buffer.

The type attribute `#no_copy` forbids giving an existing value a second
name. There is no obligation to consume it. A read-only or `mut`
parameter can borrow it if the function does not store, return, capture
or forward the value. A type cannot combine `#no_copy` and `consume`.
[D447](decisions/02-types.md#current-d447)

Reading a resource through `x T` leaves the owner free to use it after
the call. For value arguments, the path passed to `mut x T` must not
overlap another argument path in that call. Passing a resource through
`consume x T` makes the new owner responsible for it. The previous
binding can no longer be used. Write the call as `f(x)` in all three cases.
[D326](decisions/02-types.md#current-d326) · [D480](decisions/02-types.md#current-d480) ·
[D131](decisions/05-memory.md#current-d131) → [D432](decisions/02-types.md#current-d432)

A `#realtime` function cannot suspend and can call only primitives and
other `#realtime` functions. The `#realtime nogc` form also forbids
allocation on the managed heap. For cleanup and placement, see
[Runtime semantics](runtime.md).
[D172](decisions/06-concurrency.md#current-d172)

## Copying and transferring ownership

A ticket can be redeemed once. The declaration `consume ticket` makes
`ticket` the owner. The call to `into_number` takes the ticket and returns
its number. The program prints `42`. A second call would use a ticket
that the caller no longer owns.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_ticket_example.nv -->

```nova
module standalone.spec_ticket_example

type Ticket consume { number int }

fn Ticket consume @into_number() -> int { ro result = @number; consume @; result }

fn main() Io -> () {
    consume ticket = Ticket { number: 42 }
    println(ticket.into_number())
}
```

The program prints one line.

```text
42
```

- **Three levels of ownership strictness, two of them available on a type**
  ([D447](decisions/02-types.md#current-d447)): an ordinary type copies
  freely; `type X consume` — must-consume, has to be used up on every exit path
  ([D133](decisions/02-types.md#current-d133)); `#no_copy type X` — **affine: cannot be
  bound to a second name, but may be forgotten**. The third form covers the case
  where an obligation to consume is meaningless — a value holding a counter
  allocates nothing and has nothing to close, yet must not be copied, because
  every copy would become a separate counter. The trait is **declared, not
  inferred**: a structural check would see a plain number inside and conclude
  "safe to copy" — the semantics contradict the field layout.
- **Linearity is inherited by the container** ([D156](decisions/02-types.md#current-d156)): if the element is a must-consume
  type, the collection is must-consume too. A `Vec[T consume]` must be
  consumed — by a taking traversal (`for consume`), by passing it on, or by
  returning it; there is no "is the container empty" check, because emptiness
  is only known at run time. The form `Vec[T consume Cleanup[E]]` declares its
  own cleanup that walks the elements and, per
  [D432](decisions/02-types.md#current-d432), becomes affine — you may forget it, the
  compiler inserts the call. A newtype over a must-consume type (`type Tx2 Tx`)
  is the same one-value wrapper and must-consume too.
- **An empty `Vec` and an empty slice allocate nothing** ([D232](decisions/02-types.md#current-d232)): `Vec[T].new()`
  and a zero-length `[]T` have a null data pointer and `cap == len == 0`; memory is allocated only
  on the first `push` / `reserve` / `cap(n)`. At `len == 0` the pointer carries no data contract:
  it is never dereferenced or handed to `memcpy` as a source; across FFI emptiness is the pair
  `(NULL, 0)`. An empty `str`'s pointer is unspecified (the `""` literal is interned); judge it by
  `byte_len()`.
- **A plain `[T]` admits only ordinary types** ([D156](decisions/02-types.md#current-d156)): a must-consume type is substituted only into a
  `[T consume]` parameter, whose body the compiler checks strictly. A container is declared
  `type Vec[T consume]`; its methods that drop or duplicate elements are written with a plain
  `[T]` and are simply unavailable for a must-consume element. In such a type a plain-`[T]`
  method may not take `consume x T`: the consuming form is written once, with `[T consume]`
  (`E_CONSUME_PARAM_UNBOUNDED`). A method may have a pair of
  forms that differ only by the marker -- a general `[T consume]` and a fast plain `[T]`: an
  ordinary `T` takes `[T]`, a must-consume one `[T consume]`, and the results must agree (point 7,
  [D464](decisions/10-overloading.md#current-d464)).
  Order (point 8): `for consume x in v` goes from the first element to the last, while a
  `Cleanup` container's cleanup goes from the last to the first, LIFO like `defer` (D161).
- **Consuming receivers.** Transfer the whole resource or use `consume @`
  in its defining module after discharging nested obligations. This
  statement needs no `unsafe` and runs no cleanup.
- **Automatic cleanup.** A single-name `consume x = expr` binding can
  be cleaned up automatically. A `consume` parameter and the result
  binding `consume out = consume s { … }` follow the
  [runtime cleanup conditions](runtime.md#memory-and-resource-ownership).
  D432 lists typed handler operations among the cleanup cases.
  The effect operation declaration determines ownership. For example,
  given `fn take(consume t Ticket) -> int`, both `take(t Ticket)` and
  `take(t)` receive ownership. Omit `consume` in the handler parameter
  list. A handler cannot consume a borrowed argument.
  [D133](decisions/02-types.md#current-d133) →
  [D432](decisions/02-types.md#current-d432)
- **Read-only access through an alias.** If a local binding refers to
  a value through a `ro` name, access through the binding remains `ro`.
  This applies to `ro al = v`, `ro f = v.field`, and `ro e = v[i]`.
  The compiler rejects returning such an alias as mutable, including
  from an `if` or `match` arm. A fresh value, such as the result of
  `.clone()`, keeps its own access mode.
- **Tuple elements.** If you return an alias in a tuple, the compiler
  checks access against the declared type of that element.
  For `fn wrap(v []int) -> ([]int, int) => (v, v.len())`, the compiler
  reports `E_READONLY_COERCE`. Use `(ro []int, int)` as the result type.
  The check accepts a `ro` element, a fresh value, or a wholly stack
  value. [D246](decisions/02-types.md#current-d246)

In this chapter, examples use `name: value` for named attribute arguments ([D524](decisions/03-syntax.md#current-d524)). Oracle rejects the old `name = value` syntax in attributes.
