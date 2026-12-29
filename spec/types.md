# Type system

> The English and Russian editions carry equal authority.

[Specification contents](nova-spec.md)

Start with annotations and declarations, then construct values, arrays and collections.

## Type annotations

Write the type after the name, as in `value int`. The same form
applies to parameters, fields and bindings. In a record literal,
a colon separates a field name from its value, as in `id: 1`.
[D184](decisions/03-syntax.md#current-d184) (declarations and binding modes)

Under D518, module-level `mut` requires an initializer and main-thread or thread-local storage.

Local `ro` and `mut` declarations require `=` and an initializer
(`E_BINDING_REQUIRES_INIT`). Omit the type to infer it. In destructuring,
the leading mode applies to names without their own modifier. In
`ro (mut a, b) = pair`, only `a` can be reassigned.
[D486](decisions/03-syntax.md#current-d486)

> **Nova Oracle limitation.** If both type and initializer are missing, the compiler
> may ask for a type without reporting `E_BINDING_REQUIRES_INIT`.

The mode before a local name controls assignment to that name. A mode
before its type controls access to the contents.

| Local declaration | Reassign the name | Write a mutable field or element |
| --- | --- | --- |
| `ro a T` | No | No |
| `mut a T` | Yes | Yes |
| `ro a mut T` | No | Yes |
| `mut a ro T` | Yes | No |

Field restrictions still apply. For pointers, the pointee type controls
writes through the pointer.
D176 · [D246](decisions/02-types.md#current-d246)

Permission to write directly through `ro a mut T` does not by itself
authorize transfer to a second mutable binding.

> **Nova Oracle limitation.** The compiler can accept `mut b = a` for a value record
> even when it rejects the same assignment for a heap record with
> `E_READONLY_COERCE`.

For a parameter, write `a T` for read-only access, `mut a T` for mutable
access or `consume a T` for ownership transfer. Both `ro a T` and `a ro T`
raise `E_REDUNDANT_PARAM_RO`. Neither `a mut T` nor `ro a mut T` is
valid for a parameter (`E_PARAM_TYPE_POS_MUT_RETRACTED`), including
slices and fixed arrays.
D445

For results, use `-> T` or `-> ro T` for a read-only view. Nova Oracle rejects
`-> mut T` as redundant (`E_REDUNDANT_RETURN_MUT`). This does not affect
`-> *mut T`, which controls writes through a pointer. A consume type
carries its own ownership obligation. Both `-> consume T` and `-> T consume`
are invalid. [D216](decisions/02-types.md#current-d216)

## Type declarations

Write `export` before `type` to expose the type. After the record name,
write the modifiers you need in this order, as in
`export type Handle consume value priv { id int }`. For this type also
declare a consuming method such as
`fn Handle consume @close() -> () { consume @ }` (D133).
The `consume` modifier requires consumption of the whole value,
`value` selects its representation and `priv` makes fields private
by default. Omitting a modifier preserves the order of the others.
An inversion such as `value consume` raises `E_MODIFIER_ORDER`
with a suggested correction (D241).

| Form | Type |
|---|---|
| `type User { id int }` | Record |
| `type Point(int, int)` | Tuple with positional fields |
| `type Point(x int, y int)` | Tuple with named fields |
| `(file str, line int)` | Anonymous tuple with named components (D469) |
| `type Price int` | Distinct type with the underlying representation |
| `type Count alias int` | Type alias |
| `type Marker` | Unit type |
| `type Choice enum First(int) \| Second(str)` | Named sum type |
| `type Numeric set int \| f64` | Type set for bounds |

A record, a record variant or a named tuple can declare each field name only once. Different variants may share a field name.

[D17](decisions/02-types.md#current-d17) · [D52](decisions/02-types.md#current-d52) ·
[D215](decisions/02-types.md#current-d215) ·
[D310](decisions/02-types.md#current-d310) · [D406](decisions/02-types.md#current-d406).

The alias `Count` preserves the identity of `int`. The declaration of
`Price` creates a distinct type. The set `Numeric` constrains a type parameter.

A set can also bound the parameter of a receiver. `Ints` is a set of
the ten integer types, and `fn gen[T Ints] @checked_add(rhs T) -> Option[T]`
declares one checked addition for all of them. The receiver fixes `T`,
so `rhs` has the type of the receiver.

Declare a sum with a name and the `enum` marker. Use its name in parameters,
fields, bindings and function results.
Supply at least one variant. A variant can have no fields, positional fields in
parentheses, or named fields in braces. On one
line, put `|` only between variants. In a multiline declaration, start each variant
with `|`. See [Type conversions](conversions.md) for discriminants.

> **Nova Oracle limitation.** The compiler can accept `type Color | Red | Green`
> without the required `enum`.

Named tuple fields are always public (D222, amended). Both `priv` and
`pub` on a field raise `E_TUPLE_NO_PRIV`. A type-level `priv` cannot
change the default for a tuple. Use a record to restrict field access.

Implementing a protocol grants no extra access to record fields.
For example, an `@equal` method can compare a `priv(type)` field on
its receiver and on another instance of the same type. A free function
in the same module can read a `priv` field but cannot read a
`priv(type)` field (`E_PRIV_FIELD_READ`, D281). These rules apply
to both ordinary and `value` records.

D221 checks every field named in a record pattern against its visibility,
including nested fields. This applies in bindings, conditions, `match`,
`for` and `parallel for`. The rest pattern `..` binds nothing, so it
can skip inaccessible fields. Naming one raises `E_PRIV_FIELD_PATTERN`.
A literal spread `...src` copies all fields. If the caller lacks permission
to initialize a field, the spread raises `E_PRIV_FIELD_INIT_SPREAD`.
Use a factory method with access to the field.

### Temporary `consume` values in borrowing positions

When an argument or method receiver borrows a temporary `consume`
resource for reading or mutation, the resource gets a cleanup scope.
A `consume` parameter takes ownership directly (D133).
[D476](decisions/03-syntax.md#current-d476) · [D188](decisions/03-syntax.md#current-d188)

The scope covers only the expression that needs the resource.
In `f(make_ticket().number(), g())`, cleanup finishes before `g()`
runs. If the call itself borrows several temporaries, arguments are
evaluated from left to right and cleanup runs in reverse order after
the call. A loop condition creates a scope on each test. The right
operand of `&&` creates one only when evaluated. The enclosing
function's signature accounts for cleanup effects.

Both `consume ticket = make_ticket() { ticket.number() }` and
`consume ticket { ticket.number() }` for an existing binding yield
the last expression's value. If the block still owns the resource,
cleanup runs exactly once before the outer
expression continues. A resource without `@cleanup` must be consumed
explicitly (D432) or the compiler reports `D133-not-consumed`.
Temporary borrowing does not allow `ro ticket = make_ticket()`.
Diagnostics point to the source expression.

> **Nova Oracle limitation.** The compiler can reject a block with an initializer in
> expression position. A temporary in `make_ticket().number()` may go without
> cleanup.

### Recursive types and `indirect`

[D280](decisions/08-runtime.md#current-d280) defines the size of a reference. A sum represented by value follows the recursion rules in D477.

[D477](decisions/02-types.md#current-d477) defines sum representation and
explicit indirection. If a recursive payload would make the type
infinitely large, break the cycle with `indirect`. Escape analysis
determines placement under [D488](decisions/02-types.md#current-d488).

- In a sum type, write the marker before the variant name, as in
  `indirect Node(Tree, Tree)`. Indirection applies to the entire
  payload. The variant pattern binds its values directly.
- In a `value` record, write the marker after the field name, as in
  `child indirect Option[Job]`.
- The marker is also valid without recursion. A payload already
  represented by a heap reference gains no further level of indirection.

A recursive value needs a base case, such as `Leaf(int)` or `None`.
D477 distinguishes an infinite size without indirection
(`E_RECURSIVE_NEEDS_INDIRECT`) from a missing base case
(`E_RECURSIVE_NO_BASE_CASE`). An ordinary heap record can refer to
itself through its existing reference representation.

[Tree construction and matching test](../spec_tests/conformance/standalone/d477_5b_indirect_parse_only_oracle_pos.nv).

### Serialization attributes

Under D340, a value writes to a mutable `Serializer` through
`@serialize`. The static `.deserialize` method reads from a
`Deserializer` cursor. Both return a `Result`. The format is chosen
by the backend. A generated encoder writes record and named tuple
fields in declaration order, including private fields unless skipped
(D341). An explicit implementation takes precedence.

Vectors map to sequences, byte arrays to bytes and maps to string-keyed
maps (D342). By default `None` becomes null. For sums, D345 uses an
external variant tag unless the attributes specify another representation.

The JSON backend provides `json_encode` and `json_decode[T]` (D344).
It sorts map keys on output and rejects duplicate keys on input.
By default, decimal integer tokens preserve the full ranges of `int` and
`u64`. With `safe_integers: true`, encoding an integer outside
[−9007199254740991, 9007199254740991] fails with `SerLossyInteger`.
The default depth limit is 128 (D346). Decoding an `f64` as an integer
requires an integral value between −2⁵³ and 2⁵³ inclusive
(`LossyInteger` otherwise). This bound applies to floating-point input.
A negative integer cannot be decoded as unsigned (`OutOfRange`).

Import `Serialize` and `Deserialize` from `std.encoding.serde`.
Use `#impl(Serialize + Deserialize)` to request both generated methods.
Place `#serde(...)` before a type, variant or field ([D382](decisions/02-types.md#current-d382)). A library may also declare an attribute of its own ([D520](decisions/03-syntax.md#current-d520)): an ordinary record marked `#attr`. Separate keys
with commas. Repeated annotations accumulate. Unknown keys are errors
(`E_SERDE_BAD_ATTRIBUTE`). On a sum, `#serde(tag: "kind")` puts the tag
inside the object and excludes tuple variants. Add `content = "data"` to
put the payload in a separate field. The two names must differ. A content
key requires a tag. Neither key can accompany `untagged`, whose automatic
derivation is gated.

The declaration `#attr` belongs to the prefix of the record: doc-comment
lines may stand between it and the record, and do not change the target
of the attribute (D520, by the amendment of D96).

[D524](decisions/03-syntax.md#current-d524) writes a named argument as
`name: value`: `#serde(tag: "kind")`, `content: "data"`, `rename: "id"`.
The spelling with `=` is the former one and is refused with
`E_ATTR_ARGUMENT_EQUALS`; the flags (`untagged`, `default`) do not change.

For records, `rename_all` sets the naming convention (D435). A field's
`rename = "id"` overrides it. On input, try the resulting name first,
then each `alias` in declaration order. The first present key wins.
Names and aliases of different fields must not collide. If no key is
present, `default` supplies the type's zero value and `default = "make_id"`
calls a parameterless function returning the field type. Without a default,
an optional field gets `None` and a required field produces `MissingField`.

Use `skip` to omit a field in both directions. It needs a zero value or
an explicit factory and cannot have `rename`. To omit a field only on
output, use `skip_serializing_if = "is_empty"`. The named method takes
no arguments and must return `bool`. A true result omits the field.
Automatic derivation for `flatten` remains gated.

Derived record decoders reject unknown keys before reading fields (D436).
An alias counts as known, a skipped field's name as unknown. Use
`#serde(allow_unknown)` on the record to ignore extra keys.
`deny_unknown_fields` restates the default and conflicts with `allow_unknown`.

### Structural reflection

The `Reflect` protocol from `std.reflect` requires a static
`.reflect() -> TypeShape` method ([D438](decisions/02-types.md#current-d438)). A matching method suffices.
Use `#impl(Reflect)` to request synthesis. A generated record description
uses the serialized field names and omits skipped fields. A sum description
includes its tagging scheme. Recursive references use `Ref`.
The consuming library chooses how to interpret the description.

Numeric reflection preserves the exact primitive, for example
`u8.reflect()` gives `TypeShape.U8`. Use `shape.is_integer()` to classify
integer leaves. `shape.bits()` returns `Some(width)` for numeric leaves
and `None` for other shapes. `Int` and `Uint` use the target widths.
Manual descriptions can use `I128` and `U128` for 128-bit integers.
The enum cases themselves do not add Nova primitives.
The former `Float` case splits into `F32` and `F64`.
Update exhaustive matches for the expanded set of cases.

## Named tuples

A tuple groups several values. Here the fields of `Point` have names.
The declaration `ro { x, y } = point` binds each field by name.
The program prints `5`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_named_tuple_example.nv -->

```nova
module standalone.spec_named_tuple_example

type Point(x int, y int)

fn main() Io -> () {
    ro point = Point(2, 3)
    ro { x, y } = point
    println(x + y)
}
```

The program prints one line.

```text
5
```

- **Tuple with named fields.** Pass required fields by position and fields
  with defaults by name. Declare fields with defaults after required fields.
  D482 and D102 rule out `type BadOrder(a int = 7, b int)` and
  `fn g(x int = 0, y int)`. Destructure by field name with `{ x, y }`.
  Use `(x, y)` for a tuple with positional fields.
  For functions, a trailing block supplies the last parameter, which
  must have a function type. See [D43](decisions/03-syntax.md#current-d43).
  [D102](decisions/03-syntax.md#current-d102) ·
  [D215](decisions/02-types.md#current-d215) →
  [D482](decisions/02-types.md#current-d482)
- **Anonymous tuple with named components.** The result of
  `fn loc() -> (file str, line int)` is a stack value. Do not apply
  `value`. Structural identity includes names, so replacing `file` with
  `path` changes the type. Supply required components by position, as in
  `("main.nv", 42)`. Only components with defaults accept named arguments.
  Use `l.file` and `ro { file, line } = l`. Neither `.0` nor positional
  destructuring is valid. [D469](decisions/02-types.md#current-d469)

[D527](decisions/03-syntax.md#current-d527) allows `ForEach(tasks) { |task| Card(task) }` as a final positional argument. The parenthesized argument list must be nonempty and entirely positional. In `make() { |x| x }` a parameterless block still returns a closure. A signature mismatch in the new form reports `E_TRAILING_CLOSURE_SIGNATURE`. To return a function from the block after a nonempty argument list, parenthesize it as in `make(2) { (|x| x + 1) }`.

D527 covers method calls such as `obj.run(2) { |x| x + 1 }` and selection of a unique overload. Tests separately reject a closure with the wrong arity for a method and a closure with an incompatible result in an overloaded call.

> **Nova Oracle limitation.** The compiler can accept
> `type BadOrder(a int = 7, b int)`. It does not yet support the anonymous result
> `(file str, line int)`.

## Constructing values

Write record fields in braces. State the type once in a binding, as in
`ro p Pixel = { x: 2, y: 3 }` or `ro p = Pixel { x: 2, y: 3 }` for
a record named `Pixel`. In an expression body with `=>` and that same
declared record result, omit the type name before the braces. Keep
the variant name when constructing a sum variant.
[D55](decisions/02-types.md#current-d55)

To construct a record from another record, put a single spread first,
as in `ro q Pixel = { ...p, y: 3 }` (D60). The source must have the
same type as the result (D60, rule 5). Matching field names alone do not suffice.
The literal creates a new record. Explicit fields after the spread
replace the copied values. For a variable with the field's name, use
the shorthand `{ ...p, y }`. Supply all required fields.

One explicit override per field is allowed. A second explicit initializer is an error even when the expected type supplies the record name. Map keys under `#from_fields` follow the map rules. [D60](decisions/03-syntax.md#current-d60)

> **Nova Oracle limitation.** The compiler can accept `{ x: 9, ...c }`. A second
> spread triggers `E_RECORD_SPREAD_DUPLICATE`. A valid update of a `value` record
> can fail to build.

For the tuple `type Point(int, int)`, call `Point(2, 3)`. Positional
fields start at zero, as in `p.0`. On records and named tuples use
the field name, as in `p.x`. [D37](decisions/03-syntax.md#current-d37)

> **Nova Oracle limitation.** Positional access can pass checking but fail during C
> compilation.

A record field may declare a default after its type, as in `w int = 100`.
Fields with defaults come after fields without them
([D521](decisions/02-types.md#current-d521),
[D482](decisions/02-types.md#current-d482)). The literal may omit such a
field. Construction evaluates the explicit fields once, from left to right
in source order, and then the omitted defaults once each, in declaration
order. An explicit value replaces the default, which then does not run.
With a spread the source is evaluated once, then the overrides from left
to right; no default runs. A record whose every field has a default is also
built by `Rect {}`, with empty braces. In the head of `if` and in the scrutinee
of `match` the braces belong to the construct, so `Rect {}` there is not a
literal (`E_STMT_SEP_MISSING`). The effects of a default belong to the place of
construction. `#serde(default)` is a separate rule: it restores a field
that is missing in the data.

<!-- nova-example: ../spec_tests/conformance/standalone/d521_construction_example.nv -->

```nova
module standalone.d521_construction_example

fn mark(s str, v int) Io -> int {
    print("${s} ")
    v
}

fn base() Io -> Pt {
    mark("src", 0)
    Pt { x: 1, y: 2, z: 3 }
}

export type Rect {
    x int
    y int
    w int = mark("dw", 100)
    h int = mark("dh", 50)
}

export type Pt { x int, y int, z int }

fn main() Io -> () {
    print("order: ")
    ro r = Rect { x: mark("ex", 1), y: 2, h: mark("eh", 9) }
    println("${r.w} ${r.h}")
    print("spread: ")
    ro q = Pt { ...base(), z: mark("Z", 30), x: mark("X", 10) }
    println("= ${q.x} ${q.y} ${q.z}")
}
```

The program prints these lines.

```text
order: ex eh dw 100 9
spread: src Z X = 10 2 30
```

Write a fieldless variant without parentheses. If only one visible
sum declares the name, the variant name alone suffices. If several
sums declare it, resolution uses the declared type of the function
result (tail or `return`), call parameter, binding or record field.
Branches of `if` and `match` inherit the expected type of such a
position. Inference from a neighboring expression does not supply it.

Without an expected type, qualify the variant, as in `Color.Red`.
An ambiguity diagnostic must name both sums and request `Type.Variant`.
For example, `ro c = Red` is ambiguous when both `Color.Red` and `Signal.Red` are visible (`E_AMBIGUOUS_VARIANT`). [D478](decisions/02-types.md#current-d478)
For qualified record variant construction, see [D54](decisions/03-syntax.md#current-d54).

An annotation `[]T` can supply the type of an empty array.
Use `[]T.new(cap: …)` to reserve capacity. In
`HashMap[str, int].new()`, brackets supply type arguments.
In `rows[i].len()`, they index a value. In `rows.fold[int](0, add)`,
the brackets specify the accumulator type. The type of `rows` determines
the element type. A fold starts with an independent value and replaces the
accumulator with the callback result for each element. `sum(0)` uses the
same rule with addition. Empty input returns the initial value. The
accumulator type must statically exclude shared mutable state. A D131
binding transfer alone gives no such guarantee. Use `fold_into` for
accumulators with mutable heap state.

Write `[A Independent]` to carry this proof through generic code. The
compiler checks scalar values, immutable strings, and the components of
tuples, fixed arrays and value records, including after generic
substitution. Aliases and newtypes inherit the proof from their underlying
type. A shared mutable component at any depth prevents the proof.
`Independent` is a built-in bound without user implementations.
Read-only access and in-out calls still follow D246 and D326.

Use `rows.fold_into(acc, update)` to change the caller's accumulator.
The callback has type `fn(mut A, T) -> ()`. It receives the same
accumulator on each step. The call returns `()`. Empty input leaves
the accumulator untouched. The usual mutability and in-out rules apply.
[D38](decisions/03-syntax.md#current-d38) ·
[D372](decisions/02-types.md#current-d372).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_value_construction_example.nv -->

```nova
module standalone.spec_value_construction_example

type Price int
type Count alias int
type Marker
type Point(x int, y int)
type Item { label str, count Count }

type Shape enum
    | Origin
    | Offset(int, int)
    | Circle { radius int }

fn main() Io -> () {
    ro point = Point(2, 3)
    ro item = Item { label: "boxes", count: point.x + point.y }
    ro shape = Shape.Circle { radius: 4 }
    ro size = match shape {
        Origin => 0
        Offset(x, y) => x + y
        Circle { radius } => radius
    }
    ro empty []int = []
    mut items = []int.new(cap: 2)
    items.push(size)
    println("${item.label}: ${item.count}")
    println(size)
    println(empty.len())
    println(items[0])
}
```

The program prints these lines.

```text
boxes: 5
4
0
4
```

### Dynamic and fixed-length arrays

Lengths, capacities, indices and slice bounds use signed `int` (D226).
For example, `v.len()` and `v.cap()` return `int`, and `v.reserve(n)`
takes an `int` count of additional elements. On an empty array
`v.len() - 1` is `-1`, which is outside the valid index range.

The type `[]T` denotes `Vec[T]` (D239). In `[](int, int).new()` the
element type is a tuple. Rows in `[][]T` can have different lengths.

For a dynamic array, `a[i]` reads through `Index` and `a[i] = v` writes
through `MutIndex` (D238, D240). Out-of-bounds access panics. A slice
`a[lo..hi]` shares the elements from `lo` up to but excluding `hi`
(D144, D470). Its length and capacity are both `hi - lo`. Writes through
the view affect the original until growth detaches the view.

The named views in D262 also have type
`[]T` and capacity equal to their length. Use `v.slice()` for the whole
array (D410). A mutable receiver allows writes through the view.
`split_at(i)` returns the two views on either side of the cut and panics
unless `0 <= i <= v.len()`. In contrast, `first_n(n)` and `last_n(n)`
clamp the count to that range. `split_first()` and `split_last()` return
the selected element paired with the remaining view, or `None` if empty.

Import `std.collections.vec_lazy` for lazy iterators over views.
A nonpositive width `n` causes a panic. `chunks(n)` yields disjoint groups,
including a short final group. `chunks_exact(n)` drops that group.
`rchunks(n)` groups from the right, preserving order within each group.
`windows(n)` advances one element at a time and yields only full windows.

In `[2][3]int` the dimensions follow indexing order. In `a[i][j]`,
the first index selects one of two rows and the second selects one
of three elements in that row. Storage is row-major (D27).

In `[N]T` the length is known at compile time. Supply exactly `N`
elements or repeat a value, as in `ro a [3]int = [7; 3]`. A spread
is invalid in this literal. Reading or writing an index outside
`0 <= i < N` causes a panic.

Elements occupy consecutive positions in the variable or field itself
without a separate length or capacity header. Assignment such as
`mut b = a` and return from a function copy the array. For elements
containing references, the references themselves are copied. An ordinary
parameter of type `[N]T` provides read access. Changes through a `mut`
parameter are visible to the caller. For the temporary view passed
directly to a read-only `[]T` parameter, see [type conversions](#type-conversions)
(D500). An exact overload match takes precedence. There is no implicit
conversion from `[]T` to `[N]T`.

> **Nova Oracle limitation.** Repetition is not yet supported. An incorrect element
> count or spread in a fixed array literal can fail only during code generation. An
> incompatible array assignment can fail only during C compilation.

The method `a.len()` returns the `int` constant `N`. The method `a.ptr()`
returns the address of the first element as `*T` for a `ro` binding or
`*mut T` for a `mut` binding (D440). Obtaining the pointer is safe.
For pointer operations see [parameter passing](ownership.md#parameter-passing).
The caller must ensure
that the pointer is used only while the array is alive. The compiler does not
check this pointer lifetime.

For a read-only array `a` of type `[2]int`, `ro p *mut int = a.ptr()` is invalid (`E_POINTER_MUT_FROM_RO_SOURCE`). A type annotation cannot grant write access.

### Static field iteration

[D525](decisions/02-types.md#current-d525) — A named record family specializes on the nominal owner. Two packages importing the same family and owner share one type. Two fields of the same type keep distinct declaration identities even when their projected values have the same type. A name that a projected member shares with another member of the composition is refused; two ordinary fields follow the rules of records. Visibility is checked from the family declaration. The effective wire name and skip flag come from the serializer. The integrator accepted the draft on 2026-12-25. Oracle implementation and release approval are separate steps.

<!-- nova-example: ../spec_tests/conformance/standalone/d525_family_example.nv -->

```nova
module standalone.d525_family_example

#attr(field)
type Ui { hidden bool = false }

type Task {
    #ui(hidden: false)
    title str
    #serde(rename: "nextLabel")
    next_label str
    #serde(skip)
    note str
}

type Fields[T] value {
    for f in T {
        if !f.serde.skip {
            ro f str = f.serde.name
        }
    }
}

type Marked[T] value {
    for f in T {
        if Ui in f.attrs {
            ro f bool = f.ui.hidden
        }
    }
}

fn main() Io -> () {
    ro keys Fields[Task] = Fields {}
    ro flags Marked[Task] = Marked {}
    assert(!flags.title)
    println("${keys.title} ${keys.next_label}")
}
```

Expected output.

```text
title nextLabel
```

### Traversing fields in a function body

[D531](decisions/02-types.md#current-d531) was accepted for implementation on 2026-12-26. The owner requires it for 0.1.20 (plan 424cd6c52). Release is pending. Use `for f in Task.fields` to enumerate metadata without an instance. If task has type Task, `for f in task.type.fields` enumerates the same accessible fields in declaration order. Only a variable or parameter name may precede `.type`. Bind a call first, for example `ro task = load()`. The call runs once even if the traversal is empty.

<!-- nova-example: ../spec_tests/conformance/standalone/d531_types_example.nv -->

```nova
module standalone.d531_types_example

type Task { title str }

fn main() Io -> () {
    ro before = Task { title: "old" }
    ro after = Task { title: "new" }
    for f in Task.fields {
        println(before[f])
        println(after[f])
    }
}
```

Expected output after implementation.

```text
old
new
```

A descriptor belongs to a concrete type. The same f can read `before[f]` and `after[f]` on two instances of that type. A different owner is rejected during checking. The declaring module of the function determines visibility. Nested descriptors are independent. Reads preserve the exact field type. Writes through descriptors are forbidden. Ordinary indexing and `for f in T` in record declarations are unchanged.

## Collection literals

Inside square brackets list elements `[a, b]` or pairs
`[k: v, other: w]`. A top-level colon after the first expression starts
a list of pairs. Do not mix pairs with individual elements. A trailing
comma is allowed after the last pair. The expected type determines the
collection kind for `[]`. Write `[]` for an empty map. An empty
block `{}` has type `()`.

In a dynamic array literal, interleave elements and spreads, as in
`[0, ...xs, 2, ...ys]` (D60). Each source must have type `[]T` with
the same element type. Elements appear in source order. In an array literal,
`[...xs]` copies the array. Construction takes linear time in the total
length of the result.

> **Nova Oracle limitation.** An invalid spread can pass checking and fail during C
> compilation.

A key inside square brackets is an expression. The default result type
is `HashMap[K, V]`. Keys must share a type `K` and values a type `V`.
If the expected type carries `#from_pairs`, the literal constructs that
type. For `#from_fields`, use `{name: value}`, where the field name
supplies a string key. When key and value types are known, each literal
must be representable in its own position.
[D55](decisions/02-types.md#current-d55) · [D489](decisions/02-types.md#current-d489)

Pairs evaluate from left to right, key before value within each pair.
Iteration order in a `HashMap` is unspecified. In `[...base, k: v]`
spread a map of the same type at `...base`. Multiple spreads such as
`[...a, ...b]` are allowed. For repeated keys the last
entry wins. Duplicate constant keys trigger a warning. A constant key
`f32.NAN` or `f64.NAN` also requires a warning. Looking up NaN cannot
find the entry because NaN does not equal itself. With only
`[...base]`, an expected type marked `#from_pairs` selects a map spread.

Both attributes require exactly one static `new` constructor with an optional named
parameter `cap int`. A constructor without `cap` does not qualify.
For `n` pairs or fields without a spread, the compiler
calls `Type.new(cap: n)`. With spreads, the exact argument is unspecified.
The type must support insertion via `insert`. For a new entry before the first
spread it uses `insert_new` if available. This method may be private.
Otherwise it uses `insert`. During and after a spread it uses `insert`
because the key may already exist.
[D108](decisions/03-syntax.md#current-d108) · [D450](decisions/02-types.md#current-d450)

> **Nova Oracle limitation.** Returning a map literal from a function can cause
> `E_CODEGEN_TYPE_UNKNOWN` during code generation.

A type marked `#from_items` provides exactly one static constructor
`new(cap int = d)` and a method `mut @push(x T)` with one positional
parameter. The compiler calls `push` positionally and ignores its result.
`#from_items(B)` names a builder type `B` that provides these members and
`consume @finish() -> R`, which yields the value of an items body. A marked
type without a member is rejected. No type of the standard library is
marked.
[D511](decisions/03-syntax.md#current-d511).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_from_items_builder_example.nv -->

```nova
module standalone.spec_from_items_builder_example

#from_items(ListB)
type List {
    items []str
}

type ListB consume { items []str }

fn ListB.new(cap int = 0) -> Self => { items: Vec[str].new(cap: cap) }

fn ListB mut @push(elem str) -> @ { @items.push(elem) }

// nova:allow W_CONSUME_NAKED_NAME -- D511 requires the builder method named finish
fn ListB consume @finish() -> List {
    ro items = @items
    consume @
    return List { items }
}

fn words(flags []bool) -> List {
    for i in 0..flags.len() {
        if flags[i] { "b" } else { "d" }
    }
}

fn main() Io -> () {
    ro list = words([true, false, false])
    println(list.items.len())
    for w in list.items { println(w) }
}
```

```text
3
b
d
d
```

<!-- nova-example: ../spec_tests/conformance/standalone/spec_collection_literal_example.nv -->

```nova
module standalone.spec_collection_literal_example

#from_pairs
type Counted[K, V] {
    count int
    requested int
}

export fn Counted[K, V].new(cap int = 0) -> Self =>
    { count: 0, requested: cap }

fn Counted[K, V] mut @insert(_key K, _value V) -> () {
    @count += 1
}

fn main() Io -> () {
    ro counted Counted[int, str] = [1: "a", 2: "b"]
    println(counted.requested)
    println(counted.count)
}
```

The program prints these lines.

```text
2
2
```

## Extending a vector

For `v.extend(src)`, the compiler infers the source type `S` and its
iterator type `I`. The source supplies `iter() -> I`. The iterator supplies
`next() -> Option[T]`, where `T` is the element type of `v`.
The method appends the elements in iteration order.
[D264](decisions/02-types.md#current-d264)

## Numeric methods in the standard library

Call a mathematical operation as a method on its first operand.
For example, `x.hypot(y)` calculates the hypotenuse and `y.atan2(x)`
calculates the angle from the positive x-axis to the vector `(x, y)`.
Both operands have the same type, `f32` or `f64`. The result has that type.
An expression can be the receiver, as in `(x * x + y * y).sqrt()`.
Trigonometric functions and logarithms apply to floating-point numbers.
Access constants through the type, as in `f64.PI`.
See the [method signatures](../std/src/runtime/math.nv).

For integer types in `Ints`, both bounds in `x.clamp(lo, hi)` have
the type of `x`. The method returns `lo` if `x < lo`, otherwise `hi`
if `x > hi`, otherwise `x`. The library provides
[separate methods](../std/src/runtime/defaults.nv) for `f32` and `f64`
(D74).

The string methods `s.to_f32()` and `s.to_f64()` return
`Result[f32, ParseFloatError]` and `Result[f64, ParseFloatError]`,
respectively. Both accept decimal notation with an optional sign
and an optional exponent, as in `"+.5"`, `"5."` or `"-1E+2"`.
An exponent starts with `e` or `E` and contains at least one digit.
The decimal separator is a period regardless of locale. Spaces,
digit separators, hexadecimal notation, `nan` and `inf` are invalid.

Each method rounds directly to its target type. An empty string,
malformed input and overflow produce `Err` (D178).
[Parsing numbers and booleans](conversions.md#parsing-numbers-and-booleans)
describes the error variants, byte offsets and rounding of tiny values.

## Type conversions

Write `n as f64` for an explicit cast. Call `n.to_str()` to format a
number as a string. `@to_str` is declared once for every type as
`fn gen[T] @to_str() -> str`. A name such as `Point.from_polar` denotes a
constructor from another representation. The name alone does not
enable implicit conversion.
[D54](decisions/03-syntax.md#current-d54) · [D73](decisions/08-runtime.md#current-d73)

In a position with a known expected type, check for an exact match
first. A numeric literal takes the expected type if its form and value
allow it. There is no built-in implicit widening of typed numbers.
A declared `#coerce` pair follows the method rules. Operators do not
apply it.
[D489](decisions/02-types.md#current-d489) · [D491](decisions/02-types.md#current-d491)

To wrap a typed value implicitly in a sum, put `#coerce` before the sum
declaration. After type substitution, exactly one variant must have a
single parameter of the same type. If the choice is ambiguous, call a
variant constructor explicitly. For example, when returning a sum with
variants `Number(int)` and `Text(str)`, the literal `7` needs no attribute.
A parameter `n int` requires the attribute or explicit wrapping.

For a numeric literal, consider variants in its numeric family first.
With one candidate the value must be exactly representable. For example,
between `Number(i64)` and `Other(f64)`, the literal `7` selects `Number`.
With several candidates there must be a unique variant taking the
default type (`int` or `f64`). Otherwise specify the variant explicitly.

The scalar literal exception also covers collections, records and maps.
Already typed values inside a literal follow the usual rules. The same
wrapping conditions apply in `throw`, `?` and `??`.
[D55](decisions/02-types.md#current-d55) · [D496](decisions/02-types.md#current-d496)

For a method conversion, put `#coerce` before an effect-free method
of the source type with no parameters beyond the receiver. A view method grants
read-only access. Do not annotate a protocol requirement. Only one
declaration is allowed per concrete type pair. Built-in wrapping in
a newtype or sum variant takes precedence over a method. Among methods, a concrete
type pair takes precedence over a generic pattern. Only one implicit
step is allowed per position. If a method result needs wrapping in a
sum, make one step explicit.
[D429](decisions/02-types.md#current-d429)

For example, when a function returns `ro Boxed`, the `ro int` result of `b.read()` is wrapped in `Boxed.Number`.

A direct argument to a read-only `[]T` parameter can be a fixed array
`[N]T` with the same element type, including a record field or a call
result. The call receives a length-`N` view without copying or heap
allocation (D500). The argument is evaluated once. The caller keeps a
temporary array alive throughout the call.

The compiler must prove that storage remains valid while evaluating
the other arguments and during the call, including when aliases can
modify it. Neither the view nor its slices or element addresses may
outlive the call, even when passed on or captured by a closure. Without
this proof create an owned `[]T` explicitly. For local bindings, fields,
returns, and `mut` or `consume` positions, always create an owned `[]T`
explicitly. An exact overload match takes precedence. This rule neither
converts elements nor applies in reverse. Use the bound `[S Contiguous[T]]`
when any contiguous storage will do.

> **Nova Oracle limitation.** The compiler can reject a fixed array passed from a
> local variable, a field or a function result with `E7301`.

[Conversion rules and executable examples](conversions.md).

### Static variant traversal

[D532](decisions/02-types.md#current-d532) extends D52 and D520. The specification is accepted for implementation and required for 0.1.20 by plan 424cd6c52. Traverse visible declarations in source order regardless of numeric tags. Imports and specializations preserve ownership and access. The descriptor v is scoped to the loop body. Read its name via `v.name`, attributes via `v.attrs`, and nested payload fields via `v.fields`. Only a unit variant supplies `v.value` of the enclosing sum type. Payload traversal describes the schema without constructing an instance. D531 record traversal is unchanged.

Section 4a is approved for Oracle 0.1.20. `Status.variants.require_unique { |v| v.menu.wire }` checks the keys of all accessible variants at compile time before UI filtering. Tuple keys compare component by component. A duplicate identifies both declarations.

<!-- nova-example: ../spec_tests/conformance/standalone/d532_types_example.nv -->

```nova
module standalone.d532_types_example

type Status enum Planned = 30 | Active = -1 | Done = 4

fn describe(s Status) -> str => match s {
    Planned => "planned"
    Active => "active"
    Done => "done"
}

fn main() Io -> () {
    for v in Status.variants { println(describe(v.value)) }
}
```

Expected output after implementation.

```text
planned
active
done
```

### Implicit parameters (D30, D514, D529)

In `fn identity(x T) -> T` and `fn T @pair(other T) -> T`, the first
free input occurrence binds T. Ordinary type parameters cannot originate
in the result. A function alias such as `type Func alias fn() Db Io E -> ()`
binds E as an effect parameter and retains Db and Io on specialization.
