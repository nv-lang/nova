# Syntax

> The English and Russian editions carry equal authority.

## Minimal examples

In an executable program, `main` is the entry point. Its `Io` effect allows output.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_hello_example.nv -->

```nova
module standalone.spec_hello_example

fn double(x int) -> int => x * 2

fn main() Io -> () {
    println("hello")
    println(double(21))
}
```

## Template literals

A name before the opening backtick identifies the function to call.
The first argument, `parts []str`, contains the text segments.
The second, `args []T`, contains the evaluated `${expr}` values.
There is one more segment than there are values. The function
determines the result type. [D48](decisions/03-syntax.md#current-d48)

Without a tag, interpolated values are formatted through `Display`.
A backslash escapes a backtick, another backslash or a dollar sign.
Other backslash sequences are preserved as text.

A newline immediately after the opening backtick starts a block and
is excluded from the text. In a block, the compiler converts CRLF to LF
and removes the common indentation. The minimum indentation across
nonblank lines and the closing backtick line determines how much to
remove. A closing backtick on its own line preserves the final newline.
To omit it, put the backtick immediately after the last character.
[D467](decisions/03-syntax.md#current-d467)

## Byte literals and embedded files

The literal `x"deadbeef"` produces a four-byte `[]u8` in written order.
Leading zeros count. The literal `x""` is empty. Underscores, spaces
and line breaks are ignored. An odd number of hexadecimal digits raises
`E_HEX_BLOB_ODD`. An invalid character raises `E_HEX_BLOB_CHAR`.

The call `embed("path")` includes the file bytes at compile time.
The build system tracks changes to the file. For both sources, a `ro` binding views static
data without copying. Its length and capacity both equal the byte count.
A mutable binding or a `consume` transfer for mutation creates a copy
on the garbage-collected heap. Growing the copy leaves the static data intact.
D412

<!-- nova-example: ../spec_tests/conformance/standalone/spec_tagged_template_example.nv -->

```nova
module standalone.spec_tagged_template_example

fn describe(parts []str, args []int) -> str =>
    "${parts[0]}[${args[0]}]${parts[1]}"

fn main() Io -> () {
    ro count = 7
    ro tagged = describe`count=${count}.`
    ro raw = `path: C:\new`
    ro bytes = x"deadbeef"
    println(tagged)
    println(raw)
    println(bytes.len())
}
```

## Embedding files and directories

The compiler resolves the free calls `embed`, `embed_str` and `embed_dir`
before type checking. These names are reserved in that position. Method
calls with the same names follow ordinary method resolution.

Supply a string literal relative to the calling source file. Use `/` on
every platform. A nonliteral path raises `E_EMBED_ARG_NOT_STR_LITERAL`,
a backslash raises `E_EMBED_PATH_BACKSLASH`, and leaving the calling
package tree raises `E_EMBED_OUTSIDE_PROJECT`. The boundary also applies
to files visited during traversal.

| Call | Result | Missing path | Wrong kind of path |
| --- | --- | --- | --- |
| `embed("file")` | `[]u8` | `E_EMBED_NOT_FOUND` | `E_EMBED_IS_A_DIR` |
| `embed_str("file")` | `str` | `E_EMBED_NOT_FOUND` | `E_EMBED_IS_A_DIR` |
| `embed_dir("dir")` | `EmbeddedDir` | `E_EMBED_DIR_NOT_FOUND` | `E_EMBED_NOT_A_DIR` |

File contents retain their original bytes, including line endings.
`embed_str` requires UTF-8. On failure, `E_EMBED_NOT_UTF8` reports the
byte offset of the first invalid sequence. A valid result has
type `str`, just like a string literal.

### Selecting directory entries

`embed_dir` walks subdirectories recursively. It skips names beginning
with a dot unless `hidden: true` is set. This filter applies inside
the directory, so an explicitly named root such as `".assets"` is valid.
Symbolic links encountered during traversal are skipped with
`W_EMBED_DIR_SYMLINK_SKIPPED` even when hidden entries are included.

Keys are relative paths with `/` separators, normalized to Unicode NFC.
A collision raises `E_EMBED_DIR_NFC_COLLISION`. Use the normalized key
for lookup. The optional `glob` filter matches the resulting keys.
`?` matches one character except `/`. The wildcard `*` matches zero or
more characters except `/`, and `**` can also cross `/`. Other characters
match literally. Thus `glob: "**/x"` selects `nested/x` but excludes
a root-level `x` because the slash is required.

Use a string literal for `glob` and a Boolean literal for `hidden`.
A nonliteral pattern raises `E_EMBED_ARG_NOT_STR_LITERAL`. A nonliteral `hidden` value,
unknown or duplicate options, extra positional arguments and a spread after the path
raise `E_EMBED_DIR_BAD_ARG`.

A pattern cannot restore files skipped during traversal. For example,
matching `.note.example` with `"*.example"` requires `hidden: true`.
The build system tracks additions, removals and changes to embedded files.

An empty result is valid and produces `W_EMBED_DIR_EMPTY`. Non-ASCII names
produce `W_EMBED_DIR_NON_ASCII_PATH`. More than 4096 files or more than
16 MiB in total produce `W_EMBED_DIR_LARGE`.

### Reading and combining directories

An immutable `EmbeddedDir` provides `len()`, `has(path)`, sorted `paths()`
and a read-only `entries()` view. Each `EmbeddedEntry` has a `path` and
`data`. The call `get(path)` returns `Option[[]u8]`. Treat the embedded
bytes as read-only. Copy them before mutation.

Keys are case-sensitive and sorted by UTF-8 bytes. Lookup requires an
exact match. `get` neither normalizes the query nor removes `./` or resolves
`..`. It returns `None` if the key is absent.

`EmbeddedDir.new(entries)` verifies that paths are sorted and unique,
then makes a shallow copy. Invalid input causes a panic.
`merge(other)` combines the two sorted sets and panics on a shared path.
D412

## String interpolation — `"... ${expr} ..."`

In an ordinary string, `${expr}` uses `Display` and `${expr:?}` uses
`Debug`. Primitives support both. To derive both for a record, use
`#impl(Display + Debug)`. Specify at least one protocol in `#impl`
and separate names with `+`. The derived display lists field values
in declaration order, as in `Point(1, 2)`. Debug includes their names,
as in `Point { x: 1, y: 2 }`. The alternate form `${p:#?}` requests
multiline debug output. Oracle 0.1.16 can print it on one line
for a derived record formatter (plan 296, finding 43).
[D186](decisions/02-types.md#current-d186) · D229

To customize output, implement `@display(mut f Fmt)` or
`@debug(mut f Fmt)`. An explicit implementation overrides the derived
method. The formatter combines byte output through `Write` with access
to the format options. Use `f.kind()` to inspect the requested format,
`f.alternate()` to test `#` and `f.pad(bytes)` to apply padding once.
Once the formatter has applied padding, the caller must not pad again.
For composite and user-defined values, Oracle still runs the outer padding
step unconditionally. Precision does not automatically truncate these
values. A custom formatter can read `f.precision()`.

D374 · D419 → [D422](decisions/02-types.md#current-d422)

For a nongeneric record, sum, named tuple or newtype with no applicable
formatting method, derivation or conversion, plain `${x}` raises
`E_INTERP_NO_DISPLAY` and plain `${x:?}` raises
`E_DEBUG_PRINTABLE_NOT_IMPLEMENTED`.
For a richer specification such as `${x:#?}`, a missing `Debug`
implementation raises `E_BAD_FORMAT_SPEC` during the build.

### Format options

In `${expr:SPEC}`, write the options in this order.

`[[fill]align][+][#][0][width][.precision][type]`

| Option | Meaning |
| --- | --- |
| `align` | `<` left, `^` center, `>` right. An optional fill character precedes the alignment. Numbers default to right alignment, other values to left alignment. |
| `+` | Always show a numeric sign. An explicit minus flag is invalid. |
| `#` | Use alternate formatting. Integer prefixes are `0x`, `0o` and `0b`, even with uppercase hexadecimal digits. |
| `0` | Insert zeros after the sign and prefix, before the digits. |
| `width` | Minimum field width in Unicode scalar values. |
| `.precision` | Fractional digits for `f64`, truncation limit for `str`. |
| `type` | `x` or `X` for hexadecimal, `b` for binary, `o` for octal, `?` for debug output. Omit for display. |

For `n = 255`, `${n:#08X}` yields `0x0000FF` and `${n:*^7}` yields
`**255**`. Negative integers use two’s complement for hexadecimal output.

An empty specification raises `E_FORMAT_SPEC_EMPTY`, an unknown type
raises `E_FORMAT_SPEC_UNKNOWN` and extra characters after a type raise
`E_FORMAT_SPEC_TRAILING`. A malformed option such as a decimal point
without precision digits raises `E_BAD_FORMAT_SPEC`.
D258

<!-- nova-example: ../spec_tests/conformance/standalone/spec_interpolation_example.nv -->

```nova
module standalone.spec_interpolation_example

#impl(Display)
type Point { x int, y int }

fn main() Io -> () {
    ro p = Point { x: 1, y: 2 }
    println("point: ${p}")
    println("literal: \${p}")
    println("\xE9")
}
```

[D467](decisions/03-syntax.md#current-d467) defines the escape sequences
`\n \t \r \\ \" \0 \$ \xNN \u{H…}`. A backslash before a newline continues the
literal and skips leading spaces on the next line.
The escape `\u{H…}` rejects surrogates and values above U+10FFFF.
Other escape sequences are invalid. An unescaped newline raises
`E_STR_RAW_NEWLINE`. The diagnostic suggests both a backslash for
line continuation and backticks for multiline text.
Use `\${` for a literal `${`.
The form `\xNN` denotes the code point U+00NN.
Use `[]u8` for a sequence of bytes under D367.
[D44](decisions/03-syntax.md#current-d44).

## Separators

| Construct | Across lines | On one line |
|---|---|---|
| Statements | Newline | `;` |
| `match` arms | Newline | `,` |
| Record literal fields, arguments, imports, and array elements | `,` | `,` |

Spaces alone cannot separate statements or `match` arms. A semicolon
between arms is invalid. When newlines separate arms, omit commas,
including after the last arm. Argument lists, record literal fields
and element lists allow a trailing comma.
[D452](decisions/03-syntax.md#current-d452)

An unfinished expression continues across a newline, including after
a comma in a list. Put a binary operator at the end of the line.
The logical operators `&&` and `||` can also start the next line.
A leading `+` is unary. A newline before a method call starting with
`.`, a propagation operator `?`, `else` or `else if` continues the
preceding expression.
[D49](decisions/03-syntax.md#current-d49)

Oracle 0.1.16 rejects a leading `+` in a separate expression. Keep
the addition sign after the first operand when continuing a sum.
See plan 296, finding 45.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_separator_example.nv -->

```nova
module standalone.spec_separator_example

fn main() Io -> () {
    ro a = 1; ro b = 2
    ro sum = a +
        b
    ro description = match sum {
        3 => "three"
        _ => "other"
    }
    ro marker = match sum { 3 => "yes", _ => "no" }
    println("${description} ${marker}")
}
```

## Numeric literals

Write integers in decimal or with a `0x`, `0b`, or `0o` prefix.
Under [D44](decisions/03-syntax.md#current-d44), `_` separates adjacent digits.

Under [D489](decisions/02-types.md#current-d489), an integer literal takes its
expected integer type when it fits the range or an expected floating-point
type when it is exactly representable. A literal with a decimal point or
an exponent takes a floating-point type. It rounds to the nearest
representable value, as with `0.1` in `f32`. The default types are
`int` for integer literals and `f64` for fractional literals.
Use `as` for explicit conversions. A character literal has type `char`. A numeric
value whose type is already known follows [D491](decisions/02-types.md#current-d491).

Type suffixes such as `100u32` and `1.5f32` are invalid. Use a type
annotation to supply the expected type. Assigning `-1` to `u8` or
overflowing `f32` to infinity with `1e40` raises `E_LIT_OUT_OF_RANGE`.
An integer such as `16_777_217` that cannot be represented exactly
in `f32` raises `E_LIT_INEXACT` in that position. Even `2.0` is invalid
in an integer position (`E7301`).

The expected type applies recursively to elements, fields, keys and
values. A typed result constrains every `if` branch and `match` arm.
Without that context, a literal takes the type of a neighboring typed
branch. In a pattern the matched value supplies the type. See
[literal and overload selection](conversions.md#how-literals-acquire-a-type)
for integers beyond the range of `int`.

A small value does not select a narrower type (D227). Both `0xFF`
and `3_000_000_000` default to `int`. A parameter of type `u8`
accepts the literal `255` and rejects `256` at compile time. Negative
integers are out of range for every unsigned type, including `uint`.

When inferring a type argument from use, `42` contributes `int` (D499).
If the element type is already `u8`, the same literal is checked against
`u8`. Oracle 0.1.18 requires a type at `Vec.new()` even if `v.push(42)`
follows. Use `Vec[int].new()` or `Vec[u8].new()` to specify the type.

An integer literal cannot supply a pointer implicitly. Oracle 0.1.18
rejects `ro p *() = 0` with `E7301` (D227 names `E_LIT_PTR_NO_COERCE`).
Use `None` for an absent pointer of type `Option[*T]`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_numeric_literal_example.nv -->

```nova
module standalone.spec_numeric_literal_example

fn main() Io -> () {
    ro byte_value u8 = 0xC8
    ro rounded f32 = 0.1
    ro exact f32 = 16_777_216
    ro x f64 = 3.0
    println(byte_value)
    println(rounded > 0.0)
    println(exact as int)
    println(x.hypot(4.0))
}
```

## Type annotations

Write the type after the name, as in `value int`. The same form
applies to parameters, fields and bindings. In a record literal,
a colon separates a field name from its value, as in `id: 1`.
[D184](decisions/03-syntax.md#current-d184)

Local `ro` and `mut` declarations require `=` and an initializer
(`E_BINDING_REQUIRES_INIT`). Omit the type to infer it. If both type
and initializer are absent, Oracle 0.1.16 reports an expected type
without this code (plan 296, finding 48). In destructuring,
the leading mode applies to names without their own modifier. In
`ro (mut a, b) = pair`, only `a` can be reassigned.
[D486](decisions/03-syntax.md#current-d486)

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
authorize transfer to a second mutable binding. Oracle 0.1.16 rejects
`mut b = a` for a heap record with `E_READONLY_COERCE` but accepts
the tested value record. See plan 296, finding 47.

For a parameter, write `a T` for read-only access, `mut a T` for mutable
access or `consume a T` for ownership transfer. Both `ro a T` and `a ro T`
raise `E_REDUNDANT_PARAM_RO`. Neither `a mut T` nor `ro a mut T` is
valid for a parameter (`E_PARAM_TYPE_POS_MUT_RETRACTED`), including
slices and fixed arrays.
D445

For results, use `-> T` or `-> ro T` for a read-only view. Oracle rejects
`-> mut T` as redundant (`E_REDUNDANT_RETURN_MUT`). This does not affect
`-> *mut T`, which controls writes through a pointer. A consume type
carries its own ownership obligation. Both `-> consume T` and `-> T consume`
are invalid. [D216](decisions/02-types.md#current-d216)

## Rebinding a name

A `ro`, `mut`, or `consume` declaration with an existing name creates
a new binding. Its initializer reads the previous binding. The new
type and mode may differ. The assignment `x = value` updates an
existing mutable binding.

If the previous binding still owns a `consume` resource, rebinding
its name in the same scope raises `E_REBIND_LIVE_CONSUME`.
The initializer can consume the previous value before introducing
the new binding. [D347](decisions/03-syntax.md#current-d347)

A declaration can shadow a parameter. Later uses of the name refer to
the new binding. A closure retains the binding it captured at creation,
and `defer` retains the binding visible at registration. A nested block
can shadow an outer name. Leaving the block restores the outer name.

If the previous binding is still live and the initializer ignores it,
D347 specifies `W_SHADOW_UNRELATED`, suppressible with `#allow(shadow)`.
Oracle 0.1.16 does not implement this warning (plan 181, R5).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_rebinding_example.nv -->

```nova
module standalone.spec_rebinding_example

fn main() Io -> () {
    ro value = 7
    ro value = value + 1
    ro value = "count=${value}"
    println(value)
}
```

## Closures

A short closure starts with an untyped parameter list. Write `||` for
no parameters or `|x, y|` for two. Each `_` counts as a parameter but
does not introduce a usable name. An expression or block follows the
closing bar directly. Use the full form to specify parameter types,
effects or a result type. For example, `fn(x int) Io -> () => println(x)`
declares all three. Every parameter of a full closure needs a type.

A short closure needs an unambiguous signature. A function parameter,
a binding annotation, an expected return type or an element of a typed
result tuple can supply it. Otherwise the first call fixes the signature.
In the example below, `inc(41)` fixes the parameter type as `int`.
Subsequent calls must match. The body must produce the expected result.
Oracle 0.1.16 can accept a missing context or an incompatible second
call. Calling closures obtained by destructuring a returned tuple can
also fail at link time (plan 296, findings 49–50).

Free names resolve when the closure is created. Parameters of one
closure are outside the scope of its siblings. Closures capturing the
same mutable binding share updates, even after the creating function
returns. Another invocation creates a separate binding. Redeclaring
the name leaves an earlier capture attached to its original binding.
A `return` inside a closure block exits that closure.

Under [D22](decisions/03-syntax.md#current-d22),
the effects of a short closure are inferred from its body. They must fit
the contextual signature and be available where the closure is created.
Availability follows the enclosing function's effects and active
`with` handlers.

A full closure declares its own effect row under
[D62](decisions/04-effects.md#current-d62). Omitting the effect position declares
an empty row. An undeclared direct effect is an error. An undeclared
transitive effect is an error with `--strict-effects`. A marker effect
is an exception: nobody declares it, and a named function that only
calls a marked value in sequence gets no error (D493). In a function
value's type, the row specifies a minimum under
[D448](decisions/04-effects.md#current-d448). At a fiber boundary the
minimum rule has one exception: a function value passes only from a
slot whose row explicitly says `forbid Exclusive` (D493).

A full closure does not inherit the enclosing function’s effects.
A handler inside the body can handle an operation. A handler active
only when the closure is created does not cover a later call.
With `--strict-effects`, declare transitive effects on the full closure
itself or handle them inside its body.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_closure_example.nv -->

```nova
module standalone.spec_closure_example

fn main() Io -> () {
    ro inc = |x| x + 1
    ro print_value = fn(x int) Io -> () => println(x)
    print_value(inc(41))
}
```

## Function bodies and results

Write either `=> expr` or a block `{ … }` for a named function, method,
handler method or full closure. A statement block has no preceding
`=>`. In a `match` arm the arrow introduces the result even when the
result is a block. [D40](decisions/03-syntax.md#current-d40)

The expression after `=>` or the last expression of a block supplies
the result. Use `return` for an early exit from a block. It is a statement
and cannot serve as the expression after `=>`. When each branch simply
returns a value, prefer an `if` or `match` expression.
D23

In a `with` body, `return` exits the enclosing function. In a block
passed after the call parentheses, it exits that block. If the block
consists solely of a `return` with a value, Oracle 0.1.16 can fail
during C compilation (plan 296, finding 55).

An expression body can infer its result. An unannotated block returns `()`.
For any other block result, write `-> T` even if all branches return
explicitly. Omitting it raises `E_MISSING_RETURN_TYPE`. Prefer explicit
result types for exports. [D45](decisions/03-syntax.md#current-d45)
Returning a closure literal explicitly or implicitly where the function
declares a scalar result raises `E_CLOSURE_SCALAR_RETURN` (D417).

Write the unit type as `()`, including in a type argument such as
`Option[()]` (D20). Use `->` for a result type, `=>` for an expression
body or match arm, and `=` for initialization or assignment.

A function type starts with `fn`. Keep it in an alias such as
`type Callback alias fn(int) -> int`, in a parameter, field or binding
such as `cb fn(int) -> int`, and in a result such as
`fn make() -> fn(int) -> int`. Effects go after the parameter list,
as in `fn() Io -> int`. The form `(int) -> int` is invalid.

If an expression body constructs a record, spell its type once.
With an explicit result `-> Point`, write `=> { x, y }`.
With an inferred result, write `=> Point { x, y }`.

### Returning the receiver

A method with result `-> @` automatically returns the receiver itself
at the end of the body or on a bare `return`. A final expression
that produces another value is evaluated and its result discarded.
An explicit `return other` cannot substitute another object.
An explicit trailing `@`, `return @` or `=> @` raises
`E_EXPLICIT_SELF_RETURN`. Delegating to another `-> @` method is valid.
For a value receiver the result denotes a reference to the receiver.
For a heap receiver it denotes the same object. A consuming receiver
cannot return `@`.
D132 · D181 · D409

## Function arguments after call parentheses

Under [D43](decisions/03-syntax.md#current-d43), a parameterless
block can follow the call parentheses, as in `run() { … }`. Start the
block on the same line as the closing parenthesis. Pass a full closure
as the final argument, for example `apply(20, fn(x int) -> int { x + 2 })`.
A trailing `fn` after the call remains accepted during migration for
both block and `=>` bodies.

For one positional short closure with parameters, write
`people.filter{|p| p.active}.map{|p| p.name}`. Statements may precede the
result, as in `xs.map{|x| ro y = x + 1; y * 2}`. Start the opening brace
on the method name's line. Keep parentheses in control heads that reserve
the next block, free calls and calls with other arguments. The old spelling
remains accepted until the automatic migrator ships. In `make() { |x| x }`
the parameterless block returns a closure.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_function_body_example.nv -->

```nova
module standalone.spec_function_body_example

fn double(x int) => x * 2

fn run(body fn() -> int) -> int => body()

fn apply(x int, body fn(int) -> int) -> int {
    ro result = body(x)
    result
}

fn show(value int) Io {
    println(value)
}

fn main() Io -> () {
    ro first = run() { double(21) }
    ro second = apply(20, fn(x int) -> int {
        ro increment = 2
        x + increment
    })
    show(first)
    show(second)
}
```

## Operator overloading

Standard operators automatically call methods with fixed names:

<!-- nova-example: ../spec_tests/conformance/standalone/spec_operator_example.nv -->

```nova
module standalone.spec_operator_example

type Distance { units int }

fn Distance @plus(other Distance) -> Distance =>
    { units: @units + other.units }

fn Distance @compare(other Distance) -> int =>
    @units - other.units

fn main() Io -> () {
    ro left = Distance { units: 7 }
    ro right = Distance { units: 5 }
    ro total = left + right
    println(total.units)
    println(left > right)
}
```

| Operator | Method | | Operator | Method |
|---|---|---|---|
| `+` | `@plus(o)` | | `==` | `@equal(o) -> bool` |
| `-` (binary) | `@minus(o)` | | `<` | `@compare(o) -> int` |
| `-` (unary) | `@neg()` | | `<=` | `@compare(o) -> int` |
| `*` | `@times(o)` | | `>` | `@compare(o) -> int` |
| `/` | `@div(o)` | | `>=` | `@compare(o) -> int` |
| `%` | `@rem(o)` | | `!` | not overloadable (strictly `bool`) |
| `\|` | `@bitor(o)` | | `<<` | `@shl(n)` |
| `&` | `@bitand(o)` | | `>>` | `@shr(n)` |
| `^` | `@bitxor(o)` | | `~` | `@bitnot()` |
| `a[i]` | `@index(i)` | | `a[i]=v` | `mut @index(i, v)` |
| `a[x..y]` | `@index(r Range)` + `@end_index()` | | | |

`==` and `!=` use `Equal`. The default `Equal` method tests
`@compare(other) == 0`. Ordering comparisons read the sign of
`@compare`. Equality on a heap record without `Equal` tests identity.
A sum or `value` record requires an applicable equality method.
[D183](decisions/02-types.md#current-d183) ·
[D363](decisions/03-syntax.md#current-d363)

D109 provides `hash() -> u64` and `eq(other) -> bool` for `int`, `u8`, `char`, `bool` and `f64`.
Except on `bool`, use `lt`, `le`, `gt` and `ge` with an operand of the same type.
For strings, use `hash()`, `equal(other)` and `compare(other)` (D254).

For prelude protocols, D237 pairs the protocol name with the method
name. Examples include `Hash` and `@hash`, `Equal` and `@equal`,
`Compare` and `@compare`, and `Clone` and `@clone`. Use `@equal` to
implement `Equal`, even though the integer test is spelled `eq`.
`Display` and `Debug` take `mut f Fmt` in `@display` and `@debug`
(D422). Domain-specific protocols such as `Consumable` can use other names.

In Oracle 0.1.19 (`ccd406bf6`), `#impl(Hashable)` suggests `Hash`,
but the bound `[T Hashable]` reports an unknown type. For `ro a = 5`,
`a.equal(5)` passes checking and fails during code generation with
`E_PRIMITIVE_NO_PROTOCOL_METHOD`. Use `a.eq(5)` (plan 296, findings 114 and 115).

For built-in protocols that support derivation, `#impl` requests a
generated method when the type supplies none. Each field must support
the operation. Structural equality compares fields recursively, including
tuple elements and the payload of matching sum variants. Strings compare
by content. Floating-point fields follow IEEE equality, so opposite
signed zeros compare equal and a NaN compares unequal even to itself.

`a[i]` uses `Index`, and `a[i] = v` uses `MutIndex` (D240).
Compound assignment uses the corresponding operator method.
The logical operators `!`, `&&`, and `||` accept `bool` and
have fixed behavior. `&&` evaluates its right operand only if the left
one is true, and `||` only if it is false. Built-in `~` takes integers.
A user type can provide `@bitnot()`.

Operators do not implicitly coerce operands to match a method.
For `str`, using `+` is an error (`E_STR_CONCAT_PLUS`). Use interpolation
`"${a}${b}"` or `a.concat(b)`.
[D46](decisions/03-syntax.md#current-d46)

### Slice indexing

If you write slice syntax such as `x[a..b]`, `x[a..]`, `x[..b]` or
`x[a..=b]`, the type must satisfy `RangeIndex[V]`. It must provide both
`@index(r Range) -> V` and `@end_index() -> int`. The open end comes
from `end_index()`. To obtain the number of elements in a contiguous
buffer for copying, use `Contiguous[T].len()`.

If you pass an existing `Range` value as in `x[r]`, ordinary
`Index[Range, V]` suffices. That operation uses `@index`. It has no
open end to fill in.
[D238](decisions/03-syntax.md#current-d238) · [D470](decisions/03-syntax.md#current-d470) ·
[D299](decisions/02-types.md#current-d299).
[Executable slice examples](../spec_tests/conformance/standalone/d470_slice_forms.nv).

### String indexing and comparison

String offsets count UTF-8 bytes (D249, D250, D410). Use `s.byte_len()`
for the byte count in constant time and `s.bytes()[i]` for one byte.
The byte view is read-only. Use `s.bytes().clone()` for an independent
writable buffer. Neither `s.len()` (`E_STR_NO_LEN`) nor `s[i]`
(`E_STR_NO_INT_INDEX`) selects a unit.

The slice `s[a..b]` shares storage. It panics if a bound is out of range
or splits a Unicode scalar. For `"aé"`, the range `1..3` selects `"é"`.
Both `find` and `rfind` report byte offsets.

Use `s.get(a..b)` for a checked byte range. It returns `None` if a bound
is out of range or splits a scalar. Trimming, stripping and splitting
return views into the string (D251).

Under D178 V3, `trim_ascii()` removes ASCII whitespace at both ends.
Use `trim_ascii_start()` or `trim_ascii_end()` for one end. For Unicode
whitespace, import `std.unicode` and use `trim()`. Use `trim_matches(c)`
to remove repeated copies of a character at both ends. In contrast,
`strip_prefix(p)` and `strip_suffix(p)` remove one matching substring
and return `None` if it is absent.

`split(sep)` yields parts lazily. Use `collect()` for an array.
`rsplit(sep)` starts at the right. With `splitn(n, sep)` or
`rsplitn(n, sep)`, at most `n` parts are produced and the last keeps
the remainder. `split_terminator(sep)` omits a final empty part.
`split_ascii_whitespace()` skips runs of ASCII whitespace and yields
only nonempty words. `lines()` returns an array without line endings.

`split_once(sep)` and `rsplit_once(sep)` return an optional pair
at the first or last match. If there is no match, both return `None`.
Use `until(sep)` for the text before the first match and `after(sep)`
for the text after it. Without a match they return the whole string
and `""`, respectively.

Use `is_char_boundary(i)` to check a byte offset. `match_indices(needle)`
returns byte offsets and `matches(needle)` returns matching views.
`replace` changes all matches, `replacen` only the first `n`.
`repeat(n)` repeats the string. Under D178 V3, `pad_start`, `pad_end`
and `pad_center` measure width in scalars. For example,
`"é".pad_start(3, '·')` gives `"··é"`.

Iterate over Unicode scalar values of type `char` with `for c in s`.
On the iterator returned by `s.chars()`, `next()` advances and returns
`Option[char]`. Use `is_empty()` to test for exhaustion and `count()`
to count remaining scalars in linear time. The iterator has no random access.

Strings compare lexicographically by byte, independently of locale.
A proper prefix sorts first (D254).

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

## Naming conventions

A reserved word cannot name a variable, parameter, field, method, type,
function or module path component. This restriction applies even where
the grammar expects a name. There is no escape syntax. Use `input`
instead of `in` for a field. A word can occur within a longer name,
as in `if_guard` (D83).

Some words have special meaning only in a particular position.
For example, `panics` introduces a panic expectation after a test name
and is available as an identifier elsewhere (D348). The words `bench` and `raw` also
depend on position. The word `use` introduces an import, an embedded
record field or an embedded protocol. Elsewhere it is available as
an ordinary name, including a module path component (D443).

A prelude name such as `int` can be shadowed locally. D83 calls for a
warning in this case. The specific lint `W_PRELUDE_SHADOW` applies
to top-level declarations (D125). Oracle issued no warning in a probe
using the local name `int`.

A declared type name must have at least two characters
(`E_TYPE_NAME_TOO_SHORT`). Reserve single letters for type parameters.

| What | Style | Example |
|---|---|---|
| Types, effects, protocols, sum variants | **PascalCase** | `User`, `HashMap`, `Db`, `Hash`, `Some` |
| Generic parameters | **PascalCase, single-character** | `T`, `K`, `V`, `E` |
| Functions, methods (`@name`), parameters, fields, locals | **snake_case** | `parse_url`, `@deposit`, `user_id`, `created_at` |
| Constants (`const`) | **SCREAMING_SNAKE_CASE** | `MAX_PAYLOAD`, `DEFAULT_TIMEOUT` |
| Modules | **snake_case** via dots | `module admin.audit`, `module std.duration` |

Write acronyms as ordinary PascalCase words, such as `Db`, `Http`,
`Json`, and `Url`.

Build a module name from the root name followed by the directories on
the path from the root. For example, in the `http` package,
`src/server/router.nv` declares `module http.server`. See
[Modules](modules.md) for root selection and access between files.
[D78](decisions/07-modules.md#current-d78)

**Reserved method names** (operator overloading, [D46](decisions/03-syntax.md#current-d46)):
`@plus`, `@minus`, `@times`, `@div`, `@rem`, `@neg`, `@bitand`, `@bitor`,
`@bitxor`, `@bitnot`, `@shl`, `@shr`, `@equal`, `@compare`, `@index`.
The `!` operator cannot be overloaded.
Do not use them for other purposes.

**Method names**

- `T.new(...)` constructs a value. Use `T.of(a, b, c)` for a nonempty
  list of collection elements and `T.new()` for an empty collection.
  `T.from(v)` names a conversion constructor. The name imposes no
  protocol requirement. When the construction method matters, name it
  explicitly, as in `T.from_polar(...)`.
- `@to_X()` — transformation into a new owning value, when a view
  (zero-copy) does not exist in principle (`to_str()`, `to_upper()`,
  D410). `consume @into_X()` — a consuming ownership transfer
  (`into_str()`, `into_raw()`, D131). A universal `v.into()`
  (Rust-style, target type from context) does **not** exist in Nova — only
  concrete named methods.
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
- **Automatic cleanup.** A single-name `consume x = expr` binding can
  be cleaned up automatically. A `consume` parameter and the result
  binding `consume out = consume s { … }` follow the
  [runtime cleanup conditions](runtime.md#memory-and-resource-ownership).
  D432 lists typed handler operations among the cleanup cases.
  Oracle 0.1.19 (`ccd406bf6`) accepted `fn read(consume x int) -> int`
  in the effect declaration with `read(x int) -> int { x }` in the
  handler. With an ordinary parameter in the declaration, it rejected
  `consume` in the handler parameter list during parsing. These probes
  do not test resource cleanup.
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
- **Tuple with named fields.** Pass required fields by position and fields
  with defaults by name. Declare fields with defaults after required fields.
  D482 and D102 rule out `type BadOrder(a int = 7, b int)` and
  `fn g(x int = 0, y int)`. Oracle accepts the former (registry entry 1096).
  Destructure by field name with `{ x, y }`.
  Use `(x, y)` for a tuple with positional fields.
  [D102](decisions/03-syntax.md#current-d102) ·
  [D215](decisions/02-types.md#current-d215) →
  [D482](decisions/02-types.md#current-d482)
- **Anonymous tuple with named components.** The result of
  `fn loc() -> (file str, line int)` is a stack value. Do not apply
  `value`. Structural identity includes names, so replacing `file` with
  `path` changes the type. Supply required components by position, as in
  `("main.nv", 42)`. Only components with defaults accept named arguments.
  Use `l.file` and `ro { file, line } = l`. Neither `.0` nor positional
  destructuring is valid. Oracle rejects the signature before checking
  its uses (plan 296, finding 97).
  [D469](decisions/02-types.md#current-d469)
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
- `Display`/`@display(mut f Fmt)` — string representation for
  `${expr}` interpolation. Use `#impl(Display)` for a derived implementation
  ([D422](decisions/02-types.md#current-d422), [D186](decisions/02-types.md#current-d186)).
- `@hash()` — hash, `@clone()` — copy, `@iter()`/`@next()` — iterator.
- **Error names** ([D30](decisions/03-syntax.md#current-d30)) — with a type / domain:
  `ParseComplexError`, `ParseIntError`, `DbError`, `OverflowError`.
  Do not use generic `ParseError`, `ValueError`, `Exception` —
  import collisions, ambiguity for AI.

- Use `@is_X()` for a boolean predicate. Use `is` for a type test
  (D54). Both `shape is Circle` and `shape is Shape.Circle` test a variant.
  The qualifier must name the value's sum type. For `arg any`, use
  `arg is int`. Extract the variant value with `if X(n) = v` (D34).
- Use `as` for an explicit cast (D54) and `X.from` for a conversion
  through a constructor.
- Field privacy — the `priv` modifier; the `_`-prefix for "privacy by
  contract" is not used in Nova (details —
  [Visibility and module declarations](#visibility-and-module-declarations) below).
- Test names — natural-language strings: `test "insert and get"`,
  not `"test_insert_and_get"`.

### Built-in names and types

`Self` denotes the receiver type in a method or the type satisfying
a protocol. `any` accepts any value. `never` is the result type of
an expression that does not return control.
[D66](decisions/02-types.md#current-d66) · [D54](decisions/03-syntax.md#current-d54)

The prelude supplies `Option[T]`, `Result[T, E]`, `RuntimeError`
and other common types. `Effect[E]` is the type of a handler
value. See [Effects](effects.md) for standard effects and their use,
and [Runtime semantics](runtime.md) for `CallerLoc`.
[D26](decisions/08-runtime.md#current-d26) · [D50](decisions/06-concurrency.md#current-d50) ·
[D172](decisions/06-concurrency.md#current-d172) · [D468](decisions/08-runtime.md#current-d468).

Use lowercase for `int`, `uint`, `i8`, `i16`, `i32`, `i64`,
`u8`, `u16`, `u32`, `u64`, `f32`, `f64`, `str`, `bool`,
and `char`. Write a character literal in single quotes. Use
a supported escape sequence for a control character under
[D481](decisions/03-syntax.md#current-d481).
[Character escape test](../spec_tests/conformance/standalone/d481_char_escapes.nv).

## Visibility and module declarations

See [Modules](modules.md) for declaration visibility, `priv` scopes,
and initialization of module values. [D184](decisions/03-syntax.md#current-d184)

A property's read and write methods can share a name.
A reader `@name()` takes no arguments. A writer
`mut @name(v str) -> @` takes one argument and returns the mutable
receiver under D409. Call a method with parentheses under D117.
Use `xs.len()` for vector size. The expression `xs.len` accesses a field.
Overloads that differ in parameter mode follow D84: `consume`,
then `mut`, then `ro`. A candidate must be at least as specific
in every position and more specific in at least one. Candidates
that are more specific in different positions are ambiguous.
Argument validity follows the rules for the parameter mode, including D326.

### Documentation comments

Write an attribute as `#name` or `#name(…)` without square brackets
(D96). For example, `#since("1.2")` records when an item appeared.
`#hide_doc` omits it from generated documentation without changing
visibility. On a re-export, `#doc(inline)` includes the target's
documentation and `#doc(no_inline)` links to it (D105).

D106 treats fenced examples in documentation as tests when the language
is `nova` or omitted. Append comma-separated modifiers to the language.
`no_run` compiles only, `ignore` skips the example, `compile_fail`
expects rejection, `should_panic` expects a panic and `must_verify`
requires successful verification. Conflicting expectations are invalid.

To suppress a lint finding, put `// nova:allow W_CODE -- reason` on
its own line immediately above the reported line (D428). List multiple
rule IDs with commas. A missing or empty reason leaves the finding
active and raises `E_LINT_ALLOW_NO_REASON`.
In a negative fixture, `// nova:expect E_CODE -- reason` instead
identifies the expected compiler error on the next line.

To document the module, place `//!` lines after the module declaration
and imports, before the first item. The optional module summary
`#doc "Summary."` goes before `module`. It takes a single string literal
without interpolation. Repeated summaries accumulate in source order.
When both forms occur, the summary precedes the description (D101, D104).
Repeating the same text in both forms warrants a `redundant-module-doc` warning.

Place `///` before the declaration it documents, such as a
function, type or constant. For a function with `#cfg`, place `///` above
the attribute. Use ordinary comments for `module`, `import`,
local bindings and test blocks. Document a record field or sum variant
on the line above it or at the end of the element’s line, as in `lo int /// Inclusive.`
Using both forms on one element raises `E_DOC_BOTH_FORMS`. A trailing
`///` on a declaration such as a function raises `E_DOC_TRAILING_ON_DECL`.

Consecutive lines of the same kind form one block. The lexer removes
the prefix, one optional space and the common indentation of nonempty
lines. It preserves line breaks, trailing spaces and literal backslashes.
A line containing just `///` inside the block keeps a blank line.
An ordinary blank line ends the block. Four or more initial slashes
start an ordinary comment.

An empty documentation block or a `///` block without a following item
warrants a warning. A comment just before a record's closing brace has
no field to document. A separate `///` line after the last variant of a
multiline sum documents the next declaration.

Oracle can reject adjacent `//!` and `///` lines or attach the next
declaration’s description to the last sum variant. At the end of a file
an error can replace a warning. An empty block, a late `//!` or repeated
module documentation can go without a warning (plan 296, findings 80–82).

### Conditional declarations

A filename suffix before `.nv` selects a target system for a peer file
in a folder module or a standalone test. The suffixes are `_windows`,
`_linux`, `_macos`, `_unix` and `_posix`.

Put `#cfg` before `module` to select the file or before a top-level
function, type or constant to select that item. It cannot appear in an
expression. Test the target system with `os.linux` or a feature
with `feature.legacy`. Set features with `NOVA_FEATURES` or `--features`.
Combine tests with `!`, `&&` and `||` in
decreasing precedence. Parentheses group tests. For example,
`#cfg((os.linux || os.macos) && !feature.legacy)`
requires either system and the absence of the feature. All attributes
must match when several apply (D99).
Oracle can reject a second attribute before a function (plan 296, finding 79).

The compiler checks declaration syntax even for an inactive function,
but skips semantic checks of its body. Inactive functions do not
participate in name conflicts, shadowing or overload resolution.
A matching condition gives no preference between active candidates.
See [Modules](modules.md) and [D495](decisions/07-modules.md#current-d495).

## Type declarations

Write `export` before `type` to expose the type. After the record name,
write the modifiers you need in this order, as in
`export type Handle consume value priv { id int }`. For this type also
declare a consuming method such as
`fn Handle consume @close() -> () { () }` (D133).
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

[D17](decisions/02-types.md#current-d17) · [D52](decisions/02-types.md#current-d52) ·
[D215](decisions/02-types.md#current-d215) ·
[D310](decisions/02-types.md#current-d310) · [D406](decisions/02-types.md#current-d406).

The alias `Count` preserves the identity of `int`. The declaration of
`Price` creates a distinct type. The set `Numeric` constrains a type parameter.

Declare a sum with a name and the `enum` marker. Use its name in parameters,
fields, bindings and function results.
Supply at least one variant. A variant can have no fields, positional fields in
parentheses, or named fields in braces. On one
line, put `|` only between variants. In a multiline declaration, start each variant
with `|`. See [Type conversions](conversions.md) for discriminants.

Oracle 0.1.17 also accepts `type Color | Red | Green` without the required
`enum` marker (plan 296, finding 56).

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

In Oracle 0.1.17 the existing-binding probe printed `released 7` before
`7`. The compiler rejected the initializer form in expression position.
The call `make_ticket().number()` printed only `7` without cleanup
(plan 296, finding 18, registry entry 1107 for the temporary).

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
Place `#serde(...)` before a type, variant or field (D382). Separate keys
with commas. Repeated annotations accumulate. Unknown keys are errors
(`E_SERDE_BAD_ATTRIBUTE`). On a sum, `#serde(tag = "kind")` puts the tag
inside the object and excludes tuple variants. Add `content = "data"` to
put the payload in a separate field. The two names must differ. A content
key requires a tag. Neither key can accompany `untagged`, whose automatic
derivation is gated.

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
`.reflect() -> TypeShape` method (D438). A matching method suffices.
Use `#impl(Reflect)` to request synthesis. A generated record description
uses the serialized field names and omits skipped fields. A sum description
includes its tagging scheme. Recursive references use `Ref`.
The consuming library chooses how to interpret the description.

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
Oracle 0.1.18 accepts `{ x: 9, ...c }` and rejects a second spread with `E_RECORD_SPREAD_DUPLICATE`.
A valid update of a `value` record can fail to build (plan 296, findings 90–91).

For the tuple `type Point(int, int)`, call `Point(2, 3)`. Positional
fields start at zero, as in `p.0`. On records and named tuples use
the field name, as in `p.x`. In Oracle 0.1.17 the positional form
passed checking but failed during C compilation. The named form
built and ran (plan 296, finding 23).
[D37](decisions/03-syntax.md#current-d37)

Write a fieldless variant without parentheses. If only one visible
sum declares the name, the variant name alone suffices. If several
sums declare it, resolution uses the declared type of the function
result (tail or `return`), call parameter, binding or record field.
Branches of `if` and `match` inherit the expected type of such a
position. Inference from a neighboring expression does not supply it.

Without an expected type, qualify the variant, as in `Color.Red`.
An ambiguity diagnostic must name both sums and request `Type.Variant`.
Oracle 0.1.18 reports `E_AMBIGUOUS_VARIANT` for `ro c = Red` when
both `Color.Red` and `Signal.Red` are in scope (plan 296, finding 57).
[D54](decisions/03-syntax.md#current-d54) · [D478](decisions/02-types.md#current-d478)

An annotation `[]T` can supply the type of an empty array.
Use `[]T.new(cap: …)` to reserve capacity. In
`HashMap[str, int].new()`, brackets supply type arguments.
In `rows[i].len()`, they index a value.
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
Oracle rejects the repetition form in the example. Its initial check
can miss a wrong element count or spread in a fixed array literal.
The code generator rejects both. An incompatible
array assignment can pass checking and fail in Clang (plan 296, findings 89 and 92).

The method `a.len()` returns the `int` constant `N`. The method `a.ptr()`
returns the address of the first element as `*T` for a `ro` binding or
`*mut T` for a `mut` binding (D440). Obtaining the pointer is safe.
For pointer operations see [parameter passing](#parameter-passing).
The caller must ensure
that the pointer is used only while the array is alive. The compiler does not
check this pointer lifetime.

For a read-only array `a` of type `[2]int`, Oracle 0.1.18 rejects
the binding `ro p *mut int = a.ptr()` with
`E_POINTER_MUT_FROM_RO_SOURCE`. The type annotation cannot grant
write access (plan 296, finding 93).

## Pattern matching

`match` tests arms from top to bottom. Write an arm as
`pattern => result`. An optional `if condition` runs after the
pattern matches. The first matching arm whose condition holds
provides the result. Arm result types must be compatible.
An arm may use a block, `pattern => { … }` (D40).
[D19](decisions/03-syntax.md#current-d19)

| Form | Example |
|---|---|
| Literal | `0`, `"hello"`, `'a'`, `true` |
| Binding or wildcard | `value`, `_` |
| Sum variant | `Some(value)`, `None` |
| Record or tuple | `Entry { key, .. }`, `(x, y)` |
| Array | `[head, .., last]` |
| Alternatives | `Red \| Yellow` |

An array pattern without `..` requires an exact length (D59). Each
`_` skips one element. A single `..` at the start, middle or end
matches zero or more elements. Thus `[a, .., z]` needs at least two
elements. For `xs` of type `[]T`, `[head, ..rest]` binds the remaining
elements as `rest` of type `[]T`. Oracle 0.1.18 also accepted the invalid
pattern `[.., x, ..]` (plan 296, finding 109).

A record binding evaluates its source once (D411).
In `ro { x: rx, y, .. } = p`, the names are `rx` and `y`.
Nest braces to destructure a field. At each level, include `..` if
you omit fields. Value fields are copied and references remain shared.
Use `mut` instead of `ro` for mutable bindings.

Under [D486](decisions/03-syntax.md#current-d486), a variant pattern refers
to the type being matched. A qualified pattern head `Type.Variant`
names the sum explicitly.
A literal is checked against the expected type of the matched
value, including the distinction between integers and characters
(D128). To compare against a named constant, use an arm condition
such as `n if n == LIMIT`.
A variant takes precedence over a constant of the same name.
A constant used as a pattern raises `E_MATCH_CONST_PATTERN`.
An integer literal can match `f32` or `f64` if exactly representable.
Neither a character nor a fractional literal matches an integer type (D489).

Alternatives separated by `|` bind the same names with the same
types. Each name takes its value from the matching alternative.
On Oracle 0.1.17, `Pair(a, b) | Swap(b, a)` gave `12` for `a * 10 + b`
on `Swap(1, 2)` where `21` was expected (registry entry 1510).

| Position | Restrictions |
|---|---|
| Binding or `for` header | The pattern must match every possible input value of the type. |
| `match` arm | All forms in the table are available. |
| `if` or `while` condition | A single name requires `ro` or `mut`. Literals, alternatives, and a standalone `_` are rejected. |

Position restrictions apply at every depth. A condition can
declare a single binder with `if ro name = expr`. For a binding
inside a pattern, put the mode on the name, as in
`Some(mut value)` or `Some(consume value)`. An annotation on a
name checks its type. Use `..` to skip fields or elements.

In bindings and `for` headers, literals, variant constructors, array
patterns and alternatives are invalid even in nested positions
(`E_REFUTABLE_BINDING`). Destructure records and named tuples by field
name in braces and positional tuples in parentheses. Omitting elements
requires `..` in records, tuples and arrays.

The outer mode of a binding supplies the default. Override it on
individual names, as in `ro (mut a, b) = pair`. In a condition, a mode
cannot precede a compound pattern. An unmarked inner name is read-only.
A nested wildcard such as `Some(_)` is allowed subject to ownership rules.
[D34](decisions/03-syntax.md#current-d34) · [D486](decisions/03-syntax.md#current-d486)

Cover every case of a closed set, including all sum variants, both
`bool` values and every possible type in an `is T` match over a type
set. An unguarded `_` covers the remaining values. Open types usually
need a catch-all. Incomplete coverage is an error
(`E_MATCH_NON_EXHAUSTIVE`). The diagnostic lists missing variants.
D65

`match @field` borrows the field and leaves it available.
`match consume @field` transfers ownership to the arm bindings and
consumes the source. Mark an owned linear payload with `consume`.
D157 permits omission for a single forced transfer in the arm tail,
a `return`, a sum variant constructor or a record literal. An ordinary
function or method call, a capture, a borrow, a second use or `?`
does not qualify.

Neither `_` nor a name such as `_x` may discard a linear value.
A name starting with `_` cannot be read. The prefixes `_nv_`, `_nova_`,
`_at_` and `__` are reserved even in rest bindings and field shorthand
(`E_RESERVED_NAME`, D487).
[D461](decisions/03-syntax.md#current-d461)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_matching_example.nv -->

```nova
module standalone.spec_matching_example

type Payload enum First(int, str) | Second(str, int) | Empty

fn describe(value Payload) -> str => match value {
    First(n, label) if n > 0 => "${label}=${n}"
    Second(label, n) if n > 0 => "${label}=${n}"
    _ => "no positive value"
}

fn main() Io -> () {
    println(describe(Payload.First(7, "first")))
    println(describe(Payload.Second("second", 9)))
    println(describe(Payload.Second("zero", 0)))
}
```

### Record literals and patterns

When a field and its source variable share a name, write that name
once. Shorthand can appear alongside explicit fields, as in
`Entry { key, value, source: "example" }` (D52).

In a pattern, `key: name` binds the field `key` to the name `name`.
Use `..` when omitting fields, as required by D486 §3. The condition
after `if` is checked after the pattern matches.
[D17](decisions/02-types.md#current-d17) · [D486](decisions/03-syntax.md#current-d486).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_record_pattern_example.nv -->

```nova
module standalone.spec_record_pattern_example

type Entry { key str, value int, source str }

fn describe(entry Entry) -> str => match entry {
    Entry { key: name, value, .. } if value > 0 => "${name}: ${value}"
    _ => "no positive value"
}

fn main() Io -> () {
    ro key = "alice"
    ro value = 42
    println(describe(Entry { key, value, source: "example" }))
}
```

### `for`, `while`, and `loop`

In `for pattern in expr`, the expression after `in` is evaluated once
before iteration (D58). The pattern must match every element. Tuple and
record patterns are allowed. Use `..` for a partial record pattern.
Each iteration creates a new binding. Bindings are immutable by default.
Use `mut` to allow reassignment (D32, D33).

An annotation on a name in a pattern checks the element type (D486).
Oracle 0.1.17 accepted `for n int in …`. Oracle 0.1.18 rejected
`for (a int, b) in pairs` during parsing and ran the loop
`for (a, b) in [(1, 2), (3, 4)]` (plan 296, findings 15 and 58).

`break` exits the loop and `continue` starts the next iteration.
Both have type `never` (D25). Under [D485](decisions/03-syntax.md#current-d485),
`break` targets the nearest loop. A line ending with `break` supplies
no value. Only `loop` allows an expression on the same line after
`break`. In `for` and `while` a value raises `E_BREAK_VALUE_OUTSIDE_LOOP_EXPR`
even inside an enclosing `loop`. A `while` loop has no `else`.
The `continue` statement never takes a value.

Use a value-producing loop wherever an `if` expression can appear,
including an initializer, an argument, an operand or a function’s
final expression. The expected type applies to the values of the exits.
For example, in `ro a u8 = loop { break 1 }` the literal has type `u8`.
Transferring a value from a `consume` binding through `break` transfers
ownership out of the loop under the same rules as returning it from a function.

A `loop` with no `break` targeting it has type `never`. With only bare
exits it has type `()`. With value exits it has the common type of
their expressions, as for `match` arms. Mixing bare and value exits
raises `E_LOOP_BREAK_MIXED`. Incompatible values raise
`E_LOOP_BREAK_TYPE_MISMATCH`. D485 specifies these diagnostics. In the
tested examples Oracle reports `E_STMT_SEP_MISSING` at the first
value after `break`, including in `for` and `while`. These examples
do not establish exit typing or ownership transfer (plan 296, finding 16).

### Matching in a condition

`if pattern = expr` and `while pattern = expr` run the body when the
pattern matches. Names from the pattern are in scope in the body and in
an additional Boolean condition after `&&`. Use `ro` or `mut` for
a single-name pattern.
[D34](decisions/03-syntax.md#current-d34) · [D486](decisions/03-syntax.md#current-d486).

`while` evaluates its condition before each iteration. A mismatch or
a false guard ends the loop. Each iteration binds fresh values.
The loop has type `()`. The first top-level `&&` starts the guard.
Parenthesize a Boolean combination in the matched expression, as in
`if ro ok = (a || b)`. A top-level `||` there is invalid.
Oracle 0.1.18 linked a function called only in such a guard
(plan 296, finding 59).
The Carina build tested in plan 296, finding 17, rejected a pattern
name after `&&`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_control_flow_example.nv -->

```nova
module standalone.spec_control_flow_example

fn next(n int) -> Option[int] {
    if n < 3 { return Some(n) }
    None
}

fn main() Io -> () {
    ro pairs = [(1, 2), (3, 4)]
    for (a, b) in pairs {
        println(a + b)
    }

    mut n = 0
    while Some(value) = next(n) && value < 2 {
        n += 1
        println(value)
    }

}
```

## Methods and static functions

Declare a static function as `fn Account.new(…) -> Account` and call
it as `Account.new(100)`. It has no receiver. Declare an instance
method as `fn Account @balance() -> int` and call it as
`account.balance()`. A receiver may be a named type or a built-in
type. Inside the method, `@` denotes the receiver, `@total` reads a
field and `@total()` calls a method. A field and a method can share
a name.
[D35](decisions/03-syntax.md#current-d35)

| Declaration | Effect on the receiver |
|---|---|
| `fn Account @balance()` | Borrows for reading. |
| `fn Account mut @deposit(n int)` | Borrows a mutable receiver and can update it. |
| `fn Ticket consume @take()` | Takes ownership. The caller cannot use the moved value again. |

A read-only receiver forbids field writes and mutating calls through
nested fields, including shared fields. Following a `*mut T` field
can still modify its target. The field itself stays read-only.
A `*T` does not permit that write (D35, D133, D175, D246).

### Visibility and lookup

A method or static function is visible in its module by default.
Export both the type and the method for other packages. Oracle 0.1.19 (`ccd406bf6`) missed the method check (plan 296, finding 116).
An instance method cannot use `priv(file)`. Oracle 0.1.18 accepted such a
declaration and allowed a call from another file of the same module
(plan 296, finding 67).
A visible method in the receiver type's module needs no separate import. Explicitly import
the module defining an extension. Equally applicable imported
extensions are ambiguous. See the modules chapter for package scope.
[Modules](modules.md) (D286, D287, D307, D457).

A field's own visibility overrides the type's field default. Fields
are public by default. A `priv` field is accessible throughout the
module. A `priv(type)` field is accessible to instance methods and
static functions of the declaring type, including on another instance
(D220, D281).

### Argument evaluation order

The compiler evaluates the method receiver before the arguments, then
evaluates the arguments left to right in source order. The order is
observable when expressions produce effects. [D484](decisions/03-syntax.md#current-d484)
clarifies the rule in D188.

Operator operands follow the same left-to-right order (D46, D484 §6).
For `&&`, `||` and `??`, the right operand is evaluated only when
needed. Compound assignment evaluates the left side first.

[Evaluation order tests](../spec_tests/conformance/standalone/p1627_eval_order_hoisted_forms.nv).
Implementation coverage is tracked under registry entry 685.

### Method values

Capture a chosen receiver in a closure, as in `|| account.balance()`.
Use `Account.@balance` for an unbound method and `Account.new` for
a static function value. Only the unbound method needs a receiver
at call time. The bound form `account.@balance` is invalid.

[D458](decisions/02-types.md#current-d458) specifies a receiver slot in
the type, as in `fn(mut @Purse, int) -> @`. The result `@` denotes the
receiver type. The call places the receiver before the dot, as in
`x.(f)(5)`. The receiver slot comes first and distinguishes this type
from `fn(mut Purse, int) -> Purse`. Use the slot in a type annotation,
not in a function declaration. Implementation of the annotation and
call forms is deferred to v0.2 (plan 273).

Oracle 0.1.17 rejected `a.(f)(2)` and accepted `f(a, 2)`, contrary to
the D458 call form. The binding `ro f = Account.new` passed checking
but failed to build with `E_METHOD_VALUE_STATIC_UNSUPPORTED`.
In the constructor probe, `ro f fn() -> Account = || Account.new(3)`
worked. Without the annotation, `f().total` failed to build
(plan 296, finding 62).

### Type parameters on methods

Receiver type parameters follow the receiver type name. A method’s
own type parameters follow the method name, as in
`fn VecIter[T] @map[U](f fn(T) -> U) -> MapIter[VecIter[T], T, U]`.
For an array receiver, declare the element parameter before the receiver,
as in `fn[T] []T @map[U](f fn(T) -> U) -> []U`. [D35](decisions/03-syntax.md#current-d35)

For a user-defined receiver, infer the two sets of arguments independently
(D119). In `fn Box[T] @map[U](f fn(T) -> U) -> Box[U]`, the receiver
supplies `T`. In `w.map{|x| x.to_str()}` on a `Box[int]`, the parameter
`x` has type `int` and the closure result determines `U` as `str`.
The result is a `Box[str]`, so the next call on it starts with `T = str`.
A parameter of type `U` can also infer `U` directly from its argument.
Each distinct pair of types gets its own specialization. Repeating the
same pair reuses it.

A method type parameter can have its own bounds. If the arguments do not
determine `U`, supply it explicitly, as in `w.count[str]()` for a method
returning `Option[U]`. An explicit type must agree with the arguments.
Oracle 0.1.18 passed both a mismatched explicit type and a missing type
through `nova check`. The builds failed later (plan 296, findings 105 and 106).

## Delegation with `use name Type`

In a record, `use account Account` creates a field named `account`
and delegates access to fields and methods of `Account`. The wrapper
remains a distinct type. Choose a snake_case name (D30). In a record
literal or pattern use that name. Arrays and tuples can also be
embedded, for example `use data []T`. When a field separator or closing brace
immediately follows `use Account`, the declaration names an ordinary
field `use` of type `Account`. Initialize it with `Wrap { use: a }`
for a wrapper named `Wrap` and access it through `w.use`. This form
does not delegate methods. With a generic field type, as in `use Vec[T]`,
the parser can mistake the field for an embedding (D443).

Use `use _ Account` when no direct path is needed. Delegated methods
remain available, but the embedded value has no field name for a
literal, pattern or explicit call. Construct the wrapper through a
factory. Two anonymous embeddings of the same type are invalid.

For equally applicable methods, the wrapper's own method takes
precedence. Inside it, `@account.balance()` calls the embedded method.
Calling `@balance()` calls the wrapper method again. If two embedded
methods are equally applicable, an unqualified call is ambiguous.
D39 requires distinct field names. Call `w.left.read()` or
`w.right.read()`.
[D39](decisions/02-types.md#current-d39)

In Oracle, two embedded methods with the same name can cause a build
failure even without a call (plan 296, finding 61). In the example below, the short call
`audited.with_bonus(5)` worked. The short field access `audited.total`
failed during C compilation (plan 296, finding 19).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_delegation_example.nv -->

```nova
module standalone.spec_delegation_example

type Account { total int }

fn Account.new(total int) -> Account => { total }
fn Account @balance() -> int => @total
fn Account @with_bonus(bonus int) -> int => @total + bonus

type AuditedAccount {
    use account Account
    fees int
}

fn AuditedAccount @balance() -> int => @account.balance() - @fees

fn main() Io -> () {
    ro account = Account.new(100)
    ro audited = AuditedAccount { account, fees: 3 }
    ro bonus = audited.account.with_bonus(5)
    println(bonus)
    println(audited.balance())
    println(audited.account.total)
}
```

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

## Named arguments and default parameter values

In functions, methods and named tuples, declare required parameters or
fields before those with defaults.

At a call, supply required arguments only by position, from left to right.
Then override defaults by parameter name in any order, as in `by: 3`.
Argument expressions run in source order. An unknown name, binding a
parameter twice or placing a positional argument after a named one is
a compile error. In `scale(6, 3)`, the second argument is invalid because
`by` has a default. A parameterless block after the call can supply the
last function argument even when it has a default. Omit its named argument.

Each time a call omits an argument, the default expression is evaluated
at the call site. It can refer to earlier parameters and module constants.
A default can call a compile-time function with constant arguments.

Oracle accepts `x: 1` for a required parameter `x`. A default referring
to a later parameter can pass checking but fail to build when used
(plan 296, finding 64). The checker also accepts
`type BadOrder(a int = 7, b int)` (registry entry 1096). For limitations
on evaluation order, see registry entry 685.

[D43](decisions/03-syntax.md#current-d43) · [D484](decisions/03-syntax.md#current-d484) ·
[D102](decisions/03-syntax.md#current-d102) · [D482](decisions/02-types.md#current-d482)

The example prints `12` and then `18`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_default_argument_example.nv -->

```nova
module standalone.spec_default_argument_example

fn scale(value int, by int = 2) -> int => value * by

fn main() Io -> () {
    println(scale(6))
    println(scale(6, by: 3))
}
```

[Executable example](../spec_tests/conformance/standalone/spec_default_argument_example.nv).

### Variadic parameters

Declare the final parameter as `...items []T`. Inside the function,
`items` is an ordinary array of type `[]T`. Only one parameter can be
variadic. Earlier parameters can have defaults. The variadic parameter
cannot have one and receives an empty array when given no arguments
(D69, D102).

After the ordinary arguments, supply individual elements of type `T`,
spread an array of type `[]T` with `...xs`, or combine both forms.
For example, if `xs` contains `2` and `3`, the call `pack(1, ...xs, 4)`
supplies four elements in source order. Inside another variadic function,
forward the pack with `pack(...items)`. In a generic call, the compiler
infers `T` from the elements or the spread array. For an ordinary parameter
`items []T`, pass the whole array without `...`. Variadic elements cannot
be supplied by name.

When building a generic call, Oracle can fail to infer the type from
individual elements or reject an array spread. Even with explicit `[int]`,
Clang can reject the argument count in the generated C (plan 296, finding 87).

### Compile-time function evaluation

In `fn scale(const x int) -> const int { x * 3 }`, all parameters and
the result carry `const`. A direct call requires arguments that can be
evaluated at compile time. The compiler substitutes the result for
the call. For example, `scale(7)` yields `21`, including in a default
expression. A runtime argument raises `E_CONST_FN_NON_CONST_ARG` (D199).

The body can use literals, arithmetic, primitive casts with `as`, local
constants and calls to other compile-time functions. It can update
a local accumulator, use `if`, destructure tuples, records and variants
in `match`, iterate with `for` over a range and use `while` and `loop`
with `break` and `continue`. The final expression supplies the result.
The function cannot declare effects, call runtime operations or allocate
on the heap. During evaluation, a `match` with no matching arm raises
`E_CONST_FN_MATCH_EXHAUSTIVE`. An unsupported pattern raises
`E_CONST_FN_PATTERN_NOT_SUPPORTED`.

Direct and mutual recursion are allowed. The default depth limit is 256.
The attribute `#fn_eval_max_depth(N)` before a function accepts an integer
literal from 1 through 65535. The loop limit is 10,000 iterations.
Exceeding these limits raises `E_CONST_FN_EVAL_DEPTH_EXCEEDED` and
`E_CONST_FN_EVAL_ITERATIONS_EXCEEDED`, respectively. Overflow and division
by zero during evaluation raise `E_CONST_FN_EVAL_OVERFLOW` and
`E_CONST_FN_DIV_ZERO`.

When only some of the parameters and result carry `const`, the function
executes at runtime and may have effects. For example, in
`fn scale_by(const factor int, x int) -> int => x * factor`, the factor
must be known at compile time and `x` can come from runtime input.
Calls to the same function with identical constant arguments share a
specialization.

Use `const TRIPLE = scale` for a constant alias. When passed as a value,
as in `ro f = scale`, the function can be called at runtime through `f`.
When a generic function is an argument, the expected function type can
supply its type parameters. This inference does not apply when assigning
or returning the generic function name. A result such as `-> const fn(int) -> int`
allows a function to return a closure with constant arguments and
local constants substituted into its body. Call such a closure-producing
function directly. Using its name as a value raises
`E_CONST_FN_CLOSURE_FIRST_CLASS`.
For a generic function that returns a closure, supply one simple named
type per type parameter at the call site, as in `make_id[int]()`.
The expected function type does not supply these arguments.

Oracle can defer evaluation until runtime, even in a default expression.
A call through a constant alias or a local binding can fail to build.
The binding can also fail for an ordinary function. Oracle can accept
runtime input for a `const` parameter and pass both arguments to a mixed
function without specialization (plan 296, findings 83–86 and 88).

The expression `size_of[T]()` gives the size of a type in bytes and
`align_of[T]()` gives its alignment. An array `[N]T` occupies `N` times
the element size and has the alignment of the element.
For a reference representation these queries measure the reference (D280).
Inline records and tuples include padding between fields and at the end.
A sum represented by value includes a tag and space for its largest variant. Opaque types, effects and protocols
have no specified concrete layout.

## Effects in the signature

List effects after the parameters and before `->`. For example, `Io` in
`fn main() Io -> ()` is part of the function signature. Declare direct
effects explicitly in exported functions. For private functions the
compiler can infer them from the body. Effects of an inserted `@cleanup`
call count as direct effects.

The signature must account for each escaping `Fail[E]`, including failures
from nested calls. The compiler can infer this effect in private functions.
It also determines the marker effect of a closure automatically.
Other undeclared, unhandled transitive effects produce a warning by
default. With `--strict-effects` they are errors even in private functions.
For function values and the [operators `?`, `!!` and `??`](effects.md#returning-and-throwing-failures), see
[Effects](effects.md).

[D28](decisions/04-effects.md#current-d28) · [D62](decisions/04-effects.md#current-d62) ·
[D448](decisions/04-effects.md#current-d448)

## Contracts

Write contract clauses after the result type, before `{` or `=>`. The
caller must satisfy the `requires` preconditions. On normal return the
function must satisfy the `ensures` postconditions. You can repeat a
clause of either kind. All conditions must hold. In the example below,
`double_positive(21)` returns `42`. Passing `0` violates the precondition
before the body runs.

In a postcondition, `result` denotes the returned value and `old(expr)`
denotes the value of the expression on entry. For a parameter declared as `mut n int`,
Oracle 0.1.18 verified `result == old(n) + 1` after incrementing `n`
(plan 296, finding 65). In a method contract or type invariant, use
`@field` to read a receiver field. The built-in zero-argument size
queries `@len()`, `@cap()`, `@byte_len()` and `@is_empty()` are also
available (D256).

Use `invariant` for a type or loop invariant. You can append a comma
and a string literal message to a `requires`, `ensures` or `invariant`
condition. A `requires` message can use interpolation, as in
`requires x > 0, "got ${x}"`. Its values are evaluated on failure.
For `ensures` and `invariant`, use a static string. A violation at run
time causes a panic.

Both modes keep ordinary checks and `assert` unless the compiler proves
them redundant. For development-only checks, prefix a clause or `assert`
with `#debug`, as in `#debug requires x > 0`. The `--contracts=checked`
mode (the development default) keeps these checks. The
`--contracts=optimized` mode (the release default) omits them.
[D24](decisions/09-tooling.md#current-d24) ·
[D421](decisions/09-tooling.md#current-d421).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_contract_example.nv -->

```nova
module standalone.spec_contract_example

fn double_positive(x int) -> int
    requires x > 0
    ensures result > x
=> x * 2

fn main() Io -> () {
    println(double_positive(21))
}
```

### Verification

Use `ghost ro` or `ghost mut` for proof state (D110). A binding can appear
in `requires`, `ensures`, `invariant`, other ghost statements and
`#pure` bodies. Using it in executable code is an error. Ghost statements
disappear from generated C in both builds. Invariants that depend on them
are checked only by the prover, even in debug builds.

An `assert_static` condition is an intermediate proof obligation (D111).
An `assume` condition supplies a fact without proof and warrants a
`trust-introduced` warning outside a `#trusted` function. Both conditions
are checked at runtime in debug builds. Release builds erase assumptions
and proven assertions. An external function with contracts requires `#trusted`.
Callers may assume its postconditions without proof.

Use bounded quantifiers such as `forall i in 0..xs.len() : xs[i] >= 0`
or `exists i in indices : result == xs[i]` (D112). Iterate over a range
or collection and supply a pure boolean predicate. Unbounded forms are
compile errors.

D113 proposes `#must_verify_module` to apply `#must_verify` to every
function in a module. Under this proposal an unproved contract fails
compilation and `#unverified` exempts an individual function.

Oracle 0.1.18 reports `assert-static-unverified` for `assert_static`.
A successful runtime check provides no static proof.

Oracle 0.1.18 accepted both quantifiers in `requires`. In `assert_static`
both passed `nova check` but failed during C generation.

## Effect handlers

Declare an effect with `type Counter effect { fn read() -> int }` (D459).
In a handler literal such as `effect Counter { read() -> int => 42 }`,
write the operation without `fn`. The compiler can infer parameter types
from the declaration. Write the result type explicitly. It must match
the declared type. Use an expression after `=>` or a braced block as
the operation body.

In `with Counter = h { … }`, the handler `h` is active while the body
runs, including during nested calls. Separate multiple bindings with
commas before the shared body. Calling `Counter.read()` invokes the
active handler. A normal return supplies an `int` and execution resumes
at the call site.

The last expression of the body determines the type of the `with` block.
In a handler operation, `interrupt v` exits the corresponding block with
value `v`. Execution does not resume at the call site. No code may follow
`interrupt` in the same branch. If the body returns a string, the `read`
operation can exit the block with `interrupt "done"`. Using `interrupt 7`
here is incompatible with the block type. Oracle 0.1.18 reports
`E_INTERRUPT_WITH_TYPE` for this mismatch.

In the handler type `Effect[E, T]`, `T` specifies the type of the
`interrupt` value, which must be compatible with the block result.
`Effect[E]` means `Effect[E, never]` and rules out this exit.
Oracle 0.1.18 rejects the factory with `E_EFFECT_NEVER_INTERRUPTS` and
code after the exit with `E_HANDLER_DEAD_CODE` (plan 296, finding 66).
D87 · [D61](decisions/04-effects.md#current-d61) · [D434](decisions/04-effects.md#current-d434) ·
[Executable example](effects.md#declaring-and-handling-effects).

## Concurrency

In `supervised { … }`, start a child fiber with the statement
`spawn { … }`. The entry point `main` has an implicit scope. A `spawn`
statement has type `()` and cannot bind a handle for joining the child.
The scope evaluates the final expression of its body before joining
its children. On success it returns the value already computed. To read
a result after a child has finished, start the child in a nested scope
and read the result after that scope exits.

Use `detach { … }` to start a fiber that the scope does not join. This
requires the `Detach` effect unless a handler discharges it. In
`parallel for x in xs { … }`, a body of type `T` other than `()` yields
a slice `[]T` in completion order. A body of type `()` yields `()`.
Capture restrictions apply to all three forms of launch.
[D50](decisions/06-concurrency.md#current-d50) · [D92](decisions/06-concurrency.md#current-d92) ·
[D71](decisions/06-concurrency.md#current-d71) → [D414](decisions/06-concurrency.md#current-d414)

Use `spawn consume a, b { … }` or `detach consume a, b { … }` to transfer
bindings at launch. The list is checked and transferred as a unit.
In `spawn consume x = expr { … }`, the child binds the result to `x`.
An independent value gives the child a snapshot. A tracked resource
changes owners. The form `a, b = expr` is invalid. The same rules apply
to `detach`.
[D415](decisions/06-concurrency.md#current-d415) → [D503](decisions/06-concurrency.md#current-d503)

Use a single channel family in `select { … }`. A
`Some(value) = rx => { … }` arm receives a value, `None = rx => { … }`
matches a closed and empty channel, and `_ = rx => { … }` accepts either
result. A `tx.send(value) => { … }` arm sends a value. Place a guard
before the arrow, as in `Some(v) = rx if ready => { … }`. A false guard
disables its arm. If no operation is ready, a default arm `_ => { … }`
runs without waiting.

In parentheses after `supervised`, you can specify a token `cancel: tok`,
a relative timeout `timeout: duration` of type `Duration` or an absolute
deadline `deadline: instant` of type `Monotonic`. Combine the token with
either deadline form in any order. Specify each argument at most once.
With a deadline, an `on_timeout:` handler receives a `TimeoutError` and
returns a value of the body type instead of propagating the failure.

Cancellation covers the body and its children. If structural cancellation
interrupts an unmasked wait, the operation delivers internal `CANCEL`
after cleanup instead of returning. For process waits and the rules
for choosing a scope outcome, see
[Concurrency](concurrency.md).
[D408](decisions/06-concurrency.md#current-d408) → [D449](decisions/06-concurrency.md#current-d449) ·
[D94](decisions/06-concurrency.md#current-d94) ·
[D75](decisions/06-concurrency.md#current-d75) → [D442](decisions/06-concurrency.md#current-d442)

## Restricting effects

In `forbid Net Fs { … }`, the compiler rejects direct operations of
`Net` or `Fs`, calls to functions whose signatures list either effect,
and attempts to install their handlers with `with`. If an indirect
call reaches a forbidden operation, the runtime raises an error there.

To forbid effects throughout a file, place `#forbid Net Fs` before the
`module` declaration. The list ends at the end of the attribute line.
Separate effects with spaces in both forms. Commas are invalid.

In a function type, a restriction is a guarantee of the slot. Write
`fn() Net Time forbid Exclusive -> ServerResponse` without a comma
before `forbid`. To pass a function value across a fiber boundary,
the slot must explicitly forbid every marker effect, including
`Exclusive`. For a row variable, use
the bound `[E forbid Exclusive]`. The row variable alone does not carry
the guarantee. Separate effects in a type argument with spaces, as in
`Handler[Net Time]`. Neither a type argument nor a named function's
own row can contain a restriction.
[Effects](effects.md) · [D63](decisions/04-effects.md#current-d63) ·
[D448](decisions/04-effects.md#current-d448) → [D493](decisions/04-effects.md#current-d493)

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

## Protocols

Declare a set of methods as `type Measured protocol { @size() -> int }`.
An instance method requires the `@` prefix. Its receiver is read-only
by default. Write `ro`, `mut` or `consume` before `@`. A static requirement
starts with a dot, as in `.make(x int) -> Self`. A static function of the
type implements it. In a method signature, `Self` denotes the receiver
type (D66, D143, D209).

A type satisfies a protocol structurally. Calls through a parameter
`x Measured` dispatch at run time. Use a named protocol for an ordinary
parameter. An anonymous contract is allowed in a type parameter bound,
as in `[T protocol { @size() -> int }]`. Oracle 0.1.18 rejects an
anonymous contract on an ordinary parameter with
`E_ANON_PROTOCOL_PARAM` (plan 296, finding 20).
[D53](decisions/02-types.md#current-d53) · [D72](decisions/02-types.md#current-d72) ·
[D42](decisions/02-types.md#current-d42) · [D9](decisions/01-philosophy.md#current-d9) ·
[D15](decisions/02-types.md#current-d15)

### Method lookup and signature checks

At the start of a protocol body, `use Reader, Writer` combines the
methods of both protocols. You can write several `use` lines before
the methods. Cycles are invalid. Methods from different embedded
protocols conflict if their names and arities match (D145).

The method name and arity identify candidates. Both an ordinary protocol
parameter and a bound such as `[T Measured]` require a full signature
check after substitution of type parameters and `Self`. Parameter
types and modes, the receiver mode and the result type including its
qualifier (such as `-> ro T`) must match. Effect rows must be compatible.
Bounds filter overloads without increasing a candidate's rank.
In the probes, `nova check` missed both a result type mismatch and a
receiver mode mismatch. Only the type mismatch stopped the build
(plan 296, finding 21).
D176 · [D464](decisions/10-overloading.md#current-d464)

A method without a body requires an implementation. A body written as
`=> expr` or `{ … }` provides a default. The type's own implementation
takes precedence. A parameter `x Measured` or bound `[T Measured]` makes
the default available without `#impl(Measured)`. A direct call on the
concrete type needs `#impl(Measured)` to obtain the default from the
protocol. Oracle 0.1.18 built the generic call to the default method
without the attribute (plan 296, finding 70).
[D183](decisions/02-types.md#current-d183)

To check conformance at the type declaration, put one nonempty list
such as `#impl(Reader + Writer)` before the type. Before a method,
`#impl(Measured)` checks its signature and associates the protocol with
the receiver type (D268).
[D186](decisions/02-types.md#current-d186)

A literal such as `protocol Measured { size() => 7 }` creates a value
implementing the protocol. Write method names without `@` in the literal.
Supply all required instance methods. Captures follow the closure rules.
A literal cannot implement a static function.
[D142](decisions/02-types.md#current-d142)

### Protocols in function types

When assigning a function to a slot, the slot's parameter protocol must
provide every method the assigned function requires of that parameter.
Expand nested `use` declarations and exclude methods with default bodies
from the requirements.
For example, if `Detailed` includes `Measured` and adds a required method,
a function taking `Measured` and returning `int` fits a
`fn(Detailed) -> int` slot. The reverse substitution is invalid.
For results the direction reverses. The returned type must provide
every required method of the slot's result.

Oracle can accept a function returning `Measured` for a slot promising
`Detailed` (plan 296, finding 71).
Returning a concrete record as a protocol can also fail at link time
or, for a `ro` result, during C compilation (plan 296, findings 72 and 73).

If the slot takes a protocol, the function cannot demand a particular
nominal record or sum type in that position. In the reverse direction
the concrete type must satisfy the function's protocol.

For each method pair, parameter and result types after substitution of
`Self` and receiver modes must match exactly. In parameter position the
slot protocol's method row must include every effect of the corresponding
method required by the callee. For the function itself, the value's row
must include the slot's effects. An empty slot row places no restriction
on the function's effects.

When a parameter or result is itself a function, repeat the coverage
and method signature checks, including method effects, at each level.
D497 item 9 lists items 1–4, 6 and 8. It leaves the function's own
effect row at nested levels unspecified.
For example, given a slot of type `fn(fn(Alpha) -> int) -> int` and a function
of type `fn(fn(Bravo) -> int) -> int`, compare the methods of `Alpha` and `Bravo` too.
If both require `one` but its parameter is `int` in one protocol and
`str` in the other, the substitution is invalid. If the types cannot
be compared, for example because of erasure, this check alone does
not reject the substitution.

Oracle accepts both directions of substitution for nested callbacks
using `Measured` and `Detailed`, even though it rejects one direction
for direct parameters. It also misses the method parameter mismatch
in the nested `Alpha` and `Bravo` example (plan 296, finding 95).
[D497](decisions/02-types.md#current-d497) · [D448](decisions/04-effects.md#current-d448)

## Type parameters and bounds

Write type parameters in square brackets after the function or type
name, as in `fn identity[T](x T)`. The call `identity[int](7)` supplies
the type argument explicitly. In `fn[T] []T @map[U]` the first list
declares the receiver's type parameter and the second declares the
method's. D27 covers the array forms `[]T` and `[N]T`.

The bound `[T Measured]` requires the concrete type to satisfy the
protocol. Combine bounds with `+` to require all of them. An effect
cannot serve as a bound. Every parameter in a list is visible in all
bounds in that list. Both `[G Source[T], T]` and `[T, G Source[T]]`
allow the same dependency.

After required parameters, supply default types with forms such as
`[T = int]` or `[T Numeric = int]`. A default cannot refer to a later
parameter. Oracle can accept such a declaration (plan 296, finding 75).

Explicit type arguments, the binding annotation, the receiver, call
arguments and uses of the value in the same function must agree.
All branches, loops and nested blocks contribute regardless of execution
order. For example, after `mut v = Vec.new()`, the call `v.push(42)`
determines the element type as `int`. Adding `v.push("x")` even in another
branch creates a conflict. The diagnostic must identify both sites.

Passing the value to a parameter of known type, assigning it to a typed
destination, comparing it with a typed value or returning it from a
function with a declared result type can also determine the type.
Signatures remain explicit. Another function's body, parameters and
declared result do not provide inference sources for the caller.
D499 leaves inference across modules, record field types and inference
of closure parameter types from the body outside its scope. For an
unbound temporary, only explicit type arguments, an annotation if present
and call arguments contribute. The latter include the method receiver
as the `Self` argument.
The literal `42` contributes `int` without narrowing (D499, item 5).
A default applies only if no other
source determines the type. An inferred type produces the same
specialization as an explicit one (D88, D499).

If a type remains unknown, the compiler must stop before code generation,
identify the expression and unresolved argument, and suggest either
an annotation such as `mut v Vec[int] = Vec.new()` or explicit type arguments
as in `Vec[int].new()`.

In an implementation without inference from use, the check for unresolved
arguments uses explicit types, call arguments and defaults. In the probes, Oracle
failed to infer the type of `Vec.new()` from later uses including `push`
(registry entry 2055).
It can also reject that constructor with an `[]int` annotation while
accepting it with `Vec[int]` (plan 296, finding 96).
[D16](decisions/03-syntax.md#current-d16) · [D72](decisions/02-types.md#current-d72) ·
[D27](decisions/03-syntax.md#current-d27).

A generic protocol in a value position is written in full, as `Src[int]`.
The bare name `Src` and a literal with type arguments,
`protocol Src[int] { … }`, are errors: `E7310` and
`E_GENERIC_PROTOCOL_VALUE`. A bound is not a value position.
[D72](decisions/02-types.md#current-d72).

After argument type checking, bounds filter out inapplicable overloads. If bounds eliminate every
candidate, the diagnostic names the failed bound
(`E_BOUND_NOT_SATISFIED` for a protocol). A sole survivor wins without
a warning. For several survivors apply the result filter and D84
specificity rules. A narrower bound gives no priority. Without a unique
winner the call is ambiguous. Oracle can fail to build a call even with
one applicable overload and report the same build error for zero
candidates and for ambiguity (plan 296, finding 74).

After mode selection, for otherwise identical forms an ordinary type
prefers `[T]` and a must-consume type admits only `[T consume]`. A lone
`[T consume]` accepts both kinds. A lone `[T]` rejects a must-consume
type (`E_CONSUME_TYPE_ARG_UNBOUNDED`). Across several parameters the winner
must be no broader in any position and narrower in at least one.
Otherwise the choice is ambiguous.

Two overloads may differ only in the `consume` marker on a type
parameter of the function or its receiver. Their protocol bounds must
match. When they differ, linearity does not break a tie. For example,
for an ordinary type satisfying `Display`, otherwise equivalent forms
`[T consume]` and `[T Display]` are ambiguous. If parameter modes also
differ, first discard forms that fail the bound filter, then select by
mode. Linearity does not enter the mode comparison.

In a generic caller the declared bound determines the choice. With
`[T consume]`, the caller selects the `[T consume]` form even when
`int` is substituted later. With `[T]`, it selects the `[T]` form.
The author must ensure that both forms give the same observable result
for ordinary types. The compiler does not verify this.

An `#impl(P)` attribute on either form of a method applies to the method
name. Calls through the protocol follow the same selection rules.
A protocol with an ordinary `[T]` parameter excludes must-consume types.

Oracle can accept a must-consume type for a lone `[T]` form (plan 296,
finding 94). For `[T consume]` it can require consumption even for a
borrowed parameter (registry entry 1344).
[D84](decisions/10-overloading.md#current-d84) · [D464](decisions/10-overloading.md#current-d464).

### Type sets

`type Numeric set int | f64` defines a set by type identity.
`[T Numeric]` requires membership. A newtype is a member when
explicitly listed. A set can include another set. Expansion
removes duplicates and rejects cycles with `E_TYPE_SET_CYCLE`.
Signed and unsigned types can appear in the same set.

If the first member starts on a new line, prefix every member with
`|`. Protocols and effects cannot be members
(`E_TYPE_SET_MEMBER_NOT_CONCRETE`). A method declared for
the entire set counts for each member in both method lookup and
protocol conformance.

To combine a set with a protocol, write `[T Numeric + Measured]`.
A bound can combine one set with several protocols.
A second set gives `E_MULTIPLE_TYPE_SETS`.
[D310](decisions/02-types.md#current-d310).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_protocol_bound_example.nv -->

```nova
module standalone.spec_protocol_bound_example

type Measured protocol {
    @size() -> int
}

type Box { width int }
fn Box @size() -> int => @width

fn spec_measured_size[T Measured](x T) -> int => x.size()
fn spec_dynamic_size(x Measured) -> int => x.size()

type Numeric set int | f64
fn spec_twice[T Numeric](x T) -> T => x + x

fn main() Io -> () {
    ro box = Box { width: 7 }
    println(spec_measured_size(box))
    println(spec_dynamic_size(box))
    println(spec_twice(21))
}
```

## Type conversions

Write `n as f64` for an explicit cast. Call `n.to_str()` to format a
number as a string. A name such as `Point.from_polar` denotes a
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

Oracle 0.1.18 wraps the `ro int` result of `b.read()` in the returned
sum `ro Boxed` by calling the constructor for `Boxed.Number`. The same
implicit conversion could cause a crash in Oracle 0.1.17
(see plan 296, finding 76).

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
when any contiguous storage will do. Oracle rejected arrays passed from a local
binding, a field and a call result with `E7301` (registry entry 1983).

[Conversion rules and executable examples](conversions.md).

## Test blocks

A top-level `bench "name" { … }` contains exactly one `measure { … }`
block (D121). Statements before and after it run once, outside the
measurement. Only `nova bench` samples the measured block. Both names
are contextual. A string after `bench` starts the declaration, and
`measure` introduces a measurement block inside it.

Declare a test at module level as `test "name" { … }`. Write the
name in natural language under [D30](decisions/03-syntax.md#current-d30). The command `nova test` runs the
body. An ordinary test passes on normal completion (D348).
Check conditions with `assert` under [D26](decisions/08-runtime.md#current-d26).
Install an effect handler with `with` as in a function.

To expect a panic, write `test "name" panics "text" { … }`. Here
`panics` is contextual. Elsewhere it remains available as a name.
The string literal after `panics` is required. The test passes only if the body
panics and the message contains that substring, matching case. An empty
string accepts any panic. For example, `panics "eed"` matches
`panic("Needle")`, whereas `panics "needle"` does not.

Failed assertions, bounds panics and overflow panics belong to the same
class ([D13](decisions/08-runtime.md#current-d13)). A `Fail` handler cannot catch a panic. Normal completion,
an escaping `throw`, cancellation and `exit` cannot
satisfy `panics`. The expectation applies to one test. Check compilation
errors, timeouts, exit codes and program output separately (D348, D89). For process
isolation, use a standalone program marked `EXPECT_RUNTIME_PANIC` (D304).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_test_block_example.nv -->

```nova
module standalone.spec_test_block_example

type Counter effect {
    fn read() -> int
}

fn read_counter() Counter -> int => Counter.read()

test "the handler supplies a counter value" {
    ro handler = effect Counter {
        read() -> int => 7
    }
    ro result int = with Counter = handler {
        read_counter()
    }
    assert(result == 7)
}
```

## Panic

Calling `panic("message")` interrupts execution of the current fiber.
A failed `assert(condition)` also triggers a panic. The assertion message
identifies the file, line and tested expression. Supply a message with
`assert(condition, message)`. Both functions are
available without imports. A panic does not appear in the effect row.
A `Fail` handler cannot catch it. Use `throw` and `Fail[E]` for errors
the caller should handle.
[D13](decisions/08-runtime.md#current-d13)

Stack unwinding runs [cleanup](runtime.md#panic-and-process-exit).
At the fiber boundary, [supervision rules](effects.md#panic-and-supervision)
determine the outcome.
[D314](decisions/03-syntax.md#current-d314)

For an unhandled panic or failure the runtime writes a message, the
panic or throw site (`at file:line`) and propagation sites to stderr, oldest site
first. The sequence includes `?` sites and rethrow boundaries.
Calls that do not propagate the failure add no sites. The runtime
keeps the most recent 16 sites and reports how many it dropped
on overflow (D437).

With `NOVA_PANIC_FORMAT` unset or set to `text`, the report is plain text.
With `NOVA_PANIC_FORMAT=json`, the report is one JSON line starting with
the field `"nova_failure":1`. The `site` field identifies the panic or throw site,
`trace` lists propagation sites and `trace_dropped` counts omitted sites.
When `!!` turns an `Err` into a failure, the throw site is the `!!`
expression. The `Err` value may have been created earlier. Oracle can
label this site `(?)` in text output.

For a failed `assert`, Oracle can include the location only in the
message and omit the `at` line or the `site` field
(plan 296, finding 77, registry entry 2369).

The `kind` field distinguishes `fail`, `typed`, `panic` and `cancel`.
For a typed failure, `payload_type` identifies the payload type.
The `suppressed` field lists suppressed cleanup failures. The format controls output only. Access from a handler through `report()` is
specified separately. Oracle support is limited (plan 296, finding 9).
[Report fields and programmatic access](effects.md#failure-reports).
[D462](decisions/08-runtime.md#current-d462) · [D463](decisions/08-runtime.md#current-d463)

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
An invalid spread can pass Oracle checking and fail in Clang (plan 296, finding 92).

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
When a function returns a map literal, Oracle can fail during code
generation with `E_CODEGEN_TYPE_UNKNOWN` (plan 296, finding 78, registry entry 2370).
[D108](decisions/03-syntax.md#current-d108) · [D450](decisions/02-types.md#current-d450)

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

## Extending a vector

For `v.extend(src)`, the compiler infers the source type `S` and its
iterator type `I`. The source supplies `iter() -> I`. The iterator supplies
`next() -> Option[T]`, where `T` is the element type of `v`.
The method appends the elements in iteration order.
[D264](decisions/02-types.md#current-d264)
