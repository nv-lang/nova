# Ownership and borrowing

> The English and Russian editions carry equal authority.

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

When reading through a field of type `*int`, Oracle can incorrectly
require a `mut` receiver or parameter, as in `@p.read()` or `v.p.read()`
(plan 296, finding 68).

Use `p.read()` for a pointer operation and `p*.read()` for a method
of the target. Access fields as `p*.x`. Write one star per level,
as in `pp**.x`, with the stars and dot together. Neither `p*` nor
`*p` is a standalone dereference. A field write or mutating method
on the target requires a writable pointer.
[D483](decisions/02-types.md#current-d483)

Oracle 0.1.17 reported “unexpected `.` in expression” for both
`p*.x` and `p*.read()`. For the tested value record, `p.x` and
`p.read().x` passed checking (plan 296, finding 10).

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
[D326](decisions/02-types.md#current-d326) · [D480](decisions/02-types.md#current-d480)

At an `extern` boundary, use `*T` or `*mut T` for addresses.
Reference types are invalid there.

Oracle 0.1.18 accepted named local references. The example returning
a reference to a local passed checking and compilation without a run.
The checker accepted `ref ro T` and reported `E_REF_TYPE_POSITION`
for `ro ref T` (plan 296, findings 51–53).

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

Oracle 0.1.18 allowed `o.inner.n = 4` through an `inner ro Inner` field
despite the read-only view (registry entry 1495, plan 296, finding 63).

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
