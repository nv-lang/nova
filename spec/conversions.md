# Type conversions

> The English and Russian editions carry equal authority.

## Numeric conversions

A typed numeric value retains its type in arguments, returns, fields
and collection elements. To change it, use `as` or a checked conversion
method. When wrapping a value in a newtype or sum variant, its numeric
type must match the payload type after type argument substitution.

Both operands of a numeric operator must have the same concrete type.
This applies to arithmetic, shifts, other bitwise operations, comparisons
and compound assignments. For example, to add a `u8` and a `u16`, first
convert one operand to the type of the other. The compiler does not
choose the wider type for `f32` and `f64` either. Unary minus rejects
unsigned values. Operators do not apply `#coerce`.
[D405](decisions/02-types.md#current-d405) · [D491](decisions/02-types.md#current-d491)

For a numeric `match` result, typed arms must agree on one concrete
type. The compiler does not widen the narrower arm. A literal can take
the expected type if representable. Incompatible numeric widths give
`E_MATCH_ARM_WIDTH_MISMATCH` (D433 as revised by D489 and D491).

Each floating-point operation rounds once. Preserve grouping and do not
fuse `a * b + c`. D498 requires identical bits across build modes and
between constant evaluation and execution on IEEE 754 targets. D498 names
`fma` for both widths.

> **Nova Oracle limitation.** In `std.math.fma`, use `fma` for `f64` and `fma32` for
> `f32`.

### Floating-point bit operations

For `f32` and `f64`, `to_bits` and `from_bits` preserve every bit. Unary
minus flips the sign bit and `abs` clears it. Both preserve the NaN payload
and quiet/signaling bit. The pure method `x.normalize_nan()` maps any NaN to
the positive quiet NaN `0x7FC00000` (binary32) or `0x7FF8000000000000`
(binary64). It preserves all other bit patterns, including signed zeros,
infinities and subnormals. It leaves the receiver intact, is idempotent and
does not signal for signaling NaNs. Constant evaluation and execution agree.

The library extension specifies sign-bit copying for `copysign`, exact
NaN preservation and signed unit results for `signum`, sign-bit predicates,
and lossless BE, LE and NE byte conversions.
[D498](decisions/02-types.md#current-d498)

### Scalar minimum and maximum

For integers, `min` and `max` return the receiver on a tie. For `f32` and
`f64`, both operand orders yield the same bits. Of opposite signed zeros,
`min` returns `-0` and `max` returns `+0`. Two zeros of the same sign keep
that sign. With exactly one NaN, both methods return the other operand
bit for bit. Two NaNs yield the positive quiet NaN defined by D498. These
rules cover quiet and signaling NaNs in constant evaluation and execution.
[D239](decisions/02-types.md#current-d239)

### Integer arithmetic

For every member of `Ints`, overflow in `+`, `-` or `*` causes a panic
(D423). To choose a policy explicitly, use the method families illustrated
by `overflowing_add` (wrapped result and overflow flag), `checked_add`
(`None` on overflow), `wrapping_add` (modular result) and `saturating_add`
(nearest bound). Replace `add` with `sub` or `mul` for subtraction or
multiplication.

Division and remainder panic for a zero divisor and for the signed
minimum divided by `-1`, even when the mathematical remainder is zero
(D427). These checks apply in every contract mode. Both cases give
`None` with `checked_div` or `checked_rem`. The wrapping methods still
panic on zero. Unary minus requires a signed operand and panics at its
minimum. Use `checked_neg` or `wrapping_neg` to handle that boundary.

### How literals acquire a type

The position supplies the expected type, which can come from the other
operand. Without an expected type, integer literals default to `int`
and fractional literals to `f64`. For a constant expression of untyped
literals such as `40 + 60`, the result must be representable.

| Form | Rule without an explicit cast |
| --- | --- |
| Integer without a point or exponent | The value must fit the integer target's range. For `f32` or `f64` it must be exactly representable. In `f32`, `16777216` fits but `16777217` gives `E_LIT_INEXACT`. |
| Number with a point or exponent | Only `f32` and `f64` are allowed. Rounding to nearest is permitted. Overflow to infinity gives `E_LIT_OUT_OF_RANGE`. Even `2.0` cannot be assigned to `int`. |

Apply the rule recursively to fields, elements, keys and values.
In `[1, 300]` for `[]u8`, the element `300` causes `E_LIT_OUT_OF_RANGE`.
In a `match` pattern the matched value supplies the type.

An expected result type for `if` or `match` applies to every branch.
Otherwise all branches must produce one type. A literal branch takes
the type of a neighboring typed branch. For example, next to a `u32`
result, `-1` is out of range.

In overload resolution, an integer literal outside the range of `int`
but within `u64` excludes signed candidates and selects the `u64`
overload. A positive integer beyond `u64` fails for both choices.

For a sum, first consider variants in the literal's numeric family.
For example, given `I(i64)` and `F(f64)`, the integer literal `1`
selects `I`. With multiple variants in the same family, exactly one
must have the default type (`int` or `f64`). Otherwise name the variant
explicitly.
[D55](decisions/02-types.md#current-d55) · [Literal rules](syntax.md) ·
[D44](decisions/03-syntax.md#current-d44) · [D489](decisions/02-types.md#current-d489)

Literal type selection determines the value before interpolation.
[Format options](syntax.md#format-options) control its text representation.
For example, `${n:#08X}` renders the integer `255` as `0x0000FF`.

### Explicit numeric conversions

| Conversion | Result |
| --- | --- |
| Widen a signed integer to a wider signed type | Sign extension |
| Widen an unsigned integer to a type that can represent its range | Zero extension |
| Narrow an integer or reinterpret signedness | Read the low bits using the target type's width and signedness |
| Cast an integer to floating point | Exact value or IEEE rounding to nearest |
| Convert `f32` to `f64` | Exact result |
| Convert `f64` to `f32` | IEEE rounding |
| Convert floating point to an integer | Truncate toward zero, then clamp to the target range. NaN gives zero. Infinities give the bounds. |

`int` and `i64` are distinct types. So are `uint` and `u64`. Use `as`
between them even where their widths match.
[D54](decisions/03-syntax.md#current-d54) · [D129 and D130](decisions/02-types.md).

### Checked conversions

Use `to_<type>()` if you need to detect a value outside the target
integer range. The result is a `Result` with `RangeError.AboveMax`
or `RangeError.BelowMin`. When the source is floating point, the
operation truncates toward zero before checking the range. Positive
infinity gives `AboveMax`. Negative infinity and NaN give `BelowMin`.
[D430](decisions/04-effects.md#current-d430).

Each method is declared once for all integer types with the set on the
receiver. `fn gen[Ints] @to_u8() -> Result[u8, RangeError]` has no
parameter name because the receiver is its only occurrence. The call
`n.to_u8()` binds the parameter to the type of `n`.

> **Nova Oracle limitation.** Calls to `to_i16()` and `to_u8()` on `f32` and `f64`
> can fail with `E_TYPE_NOT_IN_SET`.

The example contrasts the result of `as u8` with the error from
`to_u8()`. It then shows saturation and the result of casting NaN.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_numeric_cast_example.nv -->

```nova
module standalone.spec_numeric_cast_example

fn main() Io -> () {
    ro n u32 = 300
    println(n as u8)
    match n.to_u8() {
        Ok(_) => println("unexpected value")
        Err(RangeError.AboveMax) => println("out of range")
        Err(_) => println("unexpected error")
    }

    ro f f64 = 70000.5
    println(f as i16)
    ro nan = f64.from_bits(0x7FF8000000000000)
    println(nan as i16)
}
```

The program prints these lines.

```text
44
out of range
32767
0
```

[Executable example](../spec_tests/conformance/standalone/spec_numeric_cast_example.nv).

## Parsing numbers and booleans

Call a conversion method on the source string. Integer methods such
as `to_int()`, `to_i64()` and `to_u32()` return `Result` with
`ParseIntError`. Give the radix with `radix:`. The default is 10.
Valid radices are 2 through 36. If a digit is invalid, the error is
`InvalidDigit { at int }`. The field `at` is the byte offset of the
digit. Out-of-range values return `AboveMax` or `BelowMin`.
[Integer parsing](../std/src/runtime/string/parse.nv) · [D325](decisions/04-effects.md#current-d325).

An invalid radix gives `InvalidRadix`. With a valid radix, an empty
string or a sign alone gives `Empty` for signed targets. Unsigned
targets return `Empty` for an empty string or a lone `+`. They accept a leading `+` and reject `-` with `InvalidDigit` at
offset 0. Letter digits in bases above 10 are case-insensitive.
Byte offsets start at zero.

Use `to_f32()` or `to_f64()` to parse a decimal value. Both methods
accept an optional sign and exponent and use a decimal point. They
reject whitespace, digit separators, hexadecimal notation, `nan` and
`inf`. Each method rounds directly to its target type. If the
notation is malformed, `Malformed { at int }` reports the first
invalid byte offset. If digits are missing at the end, the offset is
the byte length. For `"1e+"` it is 3. [Float parsing](../std/src/runtime/float_parse/door.nv).

For floating-point targets an empty string gives `ParseFloatError.Empty`.
Overflow toward positive or negative infinity gives `TooLarge` or
`TooSmall`, respectively. A tiny magnitude can round to a subnormal
number or zero without an error.

Use `to_bool()` to parse the exact text `"true"` or `"false"`.
An empty string gives `ParseBoolError.Empty`. Any other spelling gives
`ParseBoolError.Invalid`. [Boolean parsing](../std/src/runtime/string/parse.nv).

## Formatting values as strings

Use `to_str()` to produce the string representation of a value. For
floating-point values, the shortest format produces a decimal value
that parses back to the same floating-point value.
[D410](decisions/03-syntax.md#current-d410) · [D475](decisions/02-types.md#current-d475).

For an integer `n`, `n.to_str()` returns a `str`. The general method
`fn gen[T] @to_str() -> str` applies when the receiver has no matching
concrete method. For `[]u8`, the concrete method checks UTF-8 and
returns `Result[str, Utf8Error]`.

For custom formatting, call `f64_shortest_decimal` from
`std.runtime.fmt_buf`. A finite input gives `Some(ShortestDecimal64)`.
The `negative` field supplies the sign and the magnitude is
`significand × 10^exponent10`. Parsing with round-to-nearest, ties-to-even
recovers the original `f64` bits. For nonzero values, the significand
has the fewest possible digits and no trailing zeros. Among equally short
representations, choose the closest to the exact value, breaking ties
with an even significand. Zero has a zero significand and exponent and
retains its sign. NaN and infinities give `None`.

## `char`, `u8`, `[]u8` and `str`

### Strings and characters

Use `char` for a character at the string boundary and `u32` for its
numeric code point in Unicode algorithms (D327). Pass `c as u32` or
a representable literal such as `0xE9` to a `u32` parameter. Store code
points in `[]u32`. Byte offsets and lengths use `int` (D226).
For example, `'é'` has code point 233 and occupies two bytes in UTF-8.

`c.to_str()` encodes a character as UTF-8. The method `s.to_char()`
reads one code point and returns `Result[char, ParseCharError]`.
An empty string gives `Empty`, and multiple code points give
`TooManyChars`. [Parsing implementation](../std/src/runtime/string/parse.nv).

### Integer to character

Use `n.to_char()` to convert a Unicode scalar value. The method
returns `Result[char, CharError]`.

| Error | Condition |
| --- | --- |
| `CharError.BelowMin` | `n < 0` |
| `CharError.AboveMax` | `n > 0x10FFFF` |
| `CharError.Invalid` | `n` is in the surrogate range `0xD800..=0xDFFF` |

[D54](decisions/03-syntax.md#current-d54) · [Implementation](../std/src/runtime/char/core.nv).

The example prints the hexadecimal integer, the character `A`, and
the error case for a surrogate.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_conversions_example.nv -->

```nova
module standalone.spec_conversions_example

fn main() Io -> () {
    match "2a".to_int(radix: 16) {
        Ok(n) => println(n)
        Err(_) => println("invalid integer")
    }

    match 65.to_char() {
        Ok(c) => println(c.to_str())
        Err(_) => println("invalid code point")
    }

    match 0xD800.to_char() {
        Ok(_) => println("unexpected character")
        Err(CharError.Invalid) => println("invalid scalar")
        Err(_) => println("unexpected error")
    }
}
```

The program prints these lines.

```text
42
A
invalid scalar
```

[Executable example](../spec_tests/conformance/standalone/spec_conversions_example.nv).

### `char` → `u8`

The method `c.to_u8()` returns `Result[u8, RangeError]`. A code point above `0xFF` returns `Err(RangeError.AboveMax)`. Use `'A' as u8` or `'A' as int` for a character literal that fits, as specified by D54. The byte type is `u8` under [D367](decisions/02-types.md#current-d367).

### UTF-8 conversions

When decoding `[]u8`, the compiler selects the concrete overload under
[D84](decisions/10-overloading.md#current-d84).
[D325](decisions/04-effects.md#current-d325) defines the checked conversion.

| Call | Result |
|---|---|
| `bs.to_str()` | `Result[str, Utf8Error]`. The `byte_offset` field identifies the error offset in bytes. |
| `bs.to_str_lossy()` | `str`. Replaces malformed input with U+FFFD. |
| `unsafe { bs.to_str_unchecked() }` | `str`. Copies bytes. The caller guarantees valid UTF-8. |
| `unsafe { bs.into_str_unchecked() }` | `str`. Consumes the array and reuses its buffer. The caller guarantees valid UTF-8. |

Both `unsafe` calls require a valid byte sequence. The source array
remains available after `to_str_unchecked()`. The original binding
cannot be used after `into_str_unchecked()`.

The method `s.bytes()` returns a read-only `ro []u8` view without copying.
If a function returns this view, declare its result as `ro []u8`.
Returning the view as mutable `[]u8` raises `E_READONLY_COERCE`.
For an independent mutable buffer, call `s.bytes().clone()`.
[D410](decisions/03-syntax.md#current-d410) · [D246](decisions/02-types.md#current-d246).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_utf8_conversion_example.nv -->

```nova
module standalone.spec_utf8_conversion_example

fn decode(bytes []u8) -> str =>
    match bytes.to_str() {
        Ok(s) => s
        Err(err) => "invalid UTF-8 at ${err.byte_offset}"
    }

fn main() Io -> () {
    ro valid []u8 = [0xC3, 0xA9]
    ro invalid []u8 = [65, 0xFF]
    println(decode(valid))
    println(decode(invalid))
    println(invalid.to_str_lossy() == "A\u{FFFD}")
    println(unsafe { valid.to_str_unchecked() })
    ro owned []u8 = [0xC3, 0xA9]
    println(unsafe { owned.into_str_unchecked() })
}
```

The program prints these lines.

```text
é
invalid UTF-8 at 1
true
é
é
```

---

### Character classification and Unicode

Use `is_ascii_digit()` and `is_ascii_alphabetic()` for ASCII.
`to_ascii_uppercase()` and `to_ascii_lowercase()` return a single
`char`. The method `to_digit(radix)` returns `Some(n)` for a valid
ASCII digit or letter with value below the radix. It returns `None`
for other characters and for bases outside 2 through 36 (D252).

Unicode methods such as `is_alphabetic()`, `is_numeric()`,
`is_whitespace()` and `general_category()` are available on a `char`
without an explicit import. Import `std.unicode` for free functions
(D308). Full `to_uppercase()` and `to_lowercase()` return strings
because one scalar can map to several. Use `c.len_utf8()` for the
byte count and `c.to_str()` for text. D252 gives `encode_utf8()` the result type `str`.

> **Nova Oracle limitation.** `encode_utf8()` returns `([4]u8, int)`, the bytes and
> the number used.

Import `std.unicode` for the following string methods.
Use `to_nfd()` for canonical decomposition and `to_nfc()` for
decomposition followed by canonical composition. The corresponding
compatibility forms are `to_nfkd()` and `to_nfkc()`. Use `fold_case()`
for locale-independent caseless matching. `graphemes()` groups scalars
into grapheme clusters. `words()` includes whitespace and punctuation
segments. `sentences()` yields sentence segments (D253, D410).

### UTF-16 and code points

Import `std.encoding.utf16` for `s.encode_utf16()` and
`str.from_utf16(units)` (D255). Each scalar in the basic multilingual
plane takes one `u16`. A supplementary scalar takes a surrogate pair.
Decoding returns `Result[str, Utf16Error]`. An isolated surrogate or
a truncated pair gives `Err`. The error carries the offending unit.
A high surrogate followed by a non-low unit gives `LoneHighSurrogate`,
an unmatched low surrogate gives `LoneLowSurrogate`, and a final high
surrogate gives `TruncatedSurrogatePair`. Encoding and then decoding
a string preserves it. To obtain scalar values as integers,
use `s.to_code_points()`, which returns `[]int` (D178).

## Boolean conversions

Casting `bool` to `int`, `u8` or `f64` yields 1 for `true` and 0 for `false`. The method `b.to_str()` returns `"true"` or `"false"`. Use `str.to_bool()` to parse a boolean from a string. To test whether a number is zero, compare it with zero explicitly.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_bool_cast_example.nv -->

```nova
module standalone.spec_bool_cast_example

fn main() Io -> () {
    ro b = true
    ro n = 5
    println(b as int)
    println(b as u8)
    println(b as f64)
    println(b.to_str())
    println(n != 0)
}
```

The program prints these lines.

```text
1
1
1
true
true
```

---

## Newtype and underlying type

`type Row int` declares a distinct type. For a typed value, use
the explicit constructor `Row(n)` or the cast `n as Row`. The
constructor accepts an underlying value. The cast `r as int`
extracts the representation. An alias `type Row alias int`
retains the identity of the underlying type.
[D52](decisions/02-types.md#current-d52) · [D54](decisions/03-syntax.md#current-d54) (`as` and `is`)

An alias preserves the original fields. D52 checks field names for duplicates at the declaration.

With an expected type of `Row`, an untyped constant expression
follows the rules of the underlying type. Arithmetic on two
values of the same numeric newtype returns that type. A literal
operand takes the expected type under D489.
Do not mix operands of distinct newtypes or a newtype and a typed
value of its underlying type. Convert them to one type before the
operation. This rule also applies to compound assignments.

[D55](decisions/02-types.md#current-d55)

The constructor rejects an argument of the newtype itself. If `r`
already has type `Row`, use `r`. The required diagnostic for `Row(r)`
is `E_NEWTYPE_CTOR_SELF`.

> **Nova Oracle limitation.** The checker may miss this constructor call.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_newtype_conversion_example.nv -->

```nova
module standalone.spec_newtype_conversion_example

type Row int

fn main() Io -> () {
    ro first Row = 40 + 60
    ro underlying int = 7
    ro second = Row(underlying)
    ro third = second + 1
    println(first as int)
    println(third as int)
}
```

The program prints these lines.

```text
100
8
```

## Numeric discriminants

Declare a sum type with the `enum` keyword under [D406](decisions/02-types.md#current-d406). In the declaration below, `as int` extracts the variant’s discriminant. To map an integer to a variant, use `match` and handle numbers with no corresponding variant.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_discriminant_example.nv -->

```nova
module standalone.spec_discriminant_example

type ErrorCode enum NotFound = 404 | InternalError = 500

fn main() Io -> () => println(ErrorCode.NotFound as int)
```

The program prints one line.

```text
404
```

---

## Boolean conditions

Conditions in `if` and `while` and the operands of `&&` and `||`
have type `bool`. To test a number, use a comparison such as `n != 0`.

The `!` operator also requires `bool`. [D54](decisions/03-syntax.md#current-d54)

> **Nova Oracle limitation.** An integer condition can pass checking. Even a build
> may accept integer operands of `&&` and `||`.

Write a range test as `0 <= i && i < n`. Chaining comparisons at the
same precedence, as in `0 <= i < n` or `a == b == c`, raises
`E_CMP_CHAIN_UNSUPPORTED`. Ordering requires mutually ordered operands.
For `bool` and `unit`, equality and inequality are valid, but ordering
raises `E_RELATIONAL_OPERAND_NOT_ORDERED`. Numeric comparisons require
the same concrete type after literal adaptation.
D248 · [D405](decisions/02-types.md#current-d405)

## Implicit conversion with `#coerce`

### Function pairs ([D429](decisions/02-types.md#current-d429))

Declare `#coerce` on a source type method with no parameters beyond
the receiver. The effect row must be empty. A protocol requirement
cannot carry this attribute. Each concrete source and target pair
allows one declaration.

In a position with a known expected type, apply these rules in order.

1. An exact match, including successful type inference for a generic
   function, preserves the original expression.
2. Built-in wrapping in a newtype or sum variant takes precedence
   over a method when the wrapping is applicable.
3. For a method, look for a concrete pair first. If none exists,
   exactly one generic pattern must match. Multiple patterns for the same pair
   give `E_COERCE_DUPLICATE_PAIR`.

Only methods visible at the use site participate. Declaring a pair
that duplicates built-in wrapping in a newtype or a unique unary
sum variant gives `E_COERCE_DUPLICATE_PAIR`. For sums this prohibition
also applies without the type attribute. If different pairs make
multiple overloads applicable with no unique choice, the required
diagnostic is `E_COERCE_AMBIGUOUS`. D429 lists this check as unimplemented.

A receiver pattern can use only its own bare type parameters, as in
`Box[T]` or `Pair[K, V]`. Each argument binds as a whole. For example,
`Box[T] → T` applied to `Box[User]` produces `User`. A pattern such as
`Box[[]T]` and separate method type parameters are forbidden.
At most one implicit step applies per position. An explicit `as` cast
does not call a `#coerce` method.

- A **view** method returns a read-only borrow without allocating. The position must accept a read-only value. For example, a `str` can supply a `ro []u8` through `str @bytes()`. To obtain owned bytes, call `s.bytes().clone()`. A position that requires ownership or mutable access rejects a view with `E_READONLY_COERCE`.
- A **finalize** method moves the result out of a `consume` receiver. For example, passing a `StringBuilder` where `str` is expected calls `@into_str()` and consumes the builder. This applies to arguments, typed bindings, fields, collection elements and returns. The ordinary rules for use after consumption and cleanup apply (D131).
When `StringBuilder.into_str()` finalizes the builder, it measures the
unused buffer capacity as `cap() - byte_len()` in bytes. If that capacity is
strictly greater than 10% of the byte length and at least 1024 bytes, the
result owns an exact copy of the used bytes. Otherwise the result takes
ownership of the original buffer. The same rule applies to implicit
finalization. [D179](decisions/08-runtime.md#current-d179).

### Conversion to a sum type ([D496](decisions/02-types.md#current-d496))

For an already typed value, declare `#coerce` on the target sum. An exact match with the sum type takes precedence. Otherwise, exactly one variant must accept the value through one parameter of that exact type after generic substitution. Numeric widening does not participate (D491). Use `Type.Variant(value)` to select a variant explicitly.

The literal exception in D55 allows scalar, collection, record and map literals in a position with a known expected type to wrap in a unique matching unary variant without the attribute. An already typed value inside a literal follows the normal wrapping rule. The same conditions apply in error channels (`throw`, `?`, `??`).

If two variants match, the choice is ambiguous. For a variant with
zero or multiple parameters, use an explicit constructor. Only one
implicit step is allowed per position. An implicit function conversion
cannot be followed by implicit wrapping in a variant. Wrapping calls
the constructor directly and has the same cost as an explicit call.

The attribute alone does not guarantee allocation-free wrapping.

The standard library declares `JsonValue` and `SqlValue` with `#coerce`.
For a target sum without this attribute, wrap a typed value with an
explicit constructor call.

For example, when a function returns `ro Boxed`, the `ro int` result of `b.read()` is wrapped in `Boxed.Number`.

See [Runtime semantics](runtime.md) for placement and passing.
[D280](decisions/08-runtime.md#current-d280) gives the size and alignment of a reference. For a sum represented by value, these queries describe the inline representation defined by D477.

[D477](decisions/02-types.md#current-d477) → [D488](decisions/02-types.md#current-d488)

---

## Names for conversions and constructors

For a conversion of an existing value, define a method on the source
type. Use `to_<target>()` for a conversion that leaves ownership with
the caller. If conversion can fail, return `Result`. Use a specific
`into_<target>()` method with a `consume` receiver for a conversion
that takes ownership. [D325](decisions/04-effects.md#current-d325) ·
[D410](decisions/03-syntax.md#current-d410)

Use names such as `from_polar` for construction from a representation
described by several values. Use `Type.new(...)` as the ordinary
constructor. Use the prefix `try_` only when there is a corresponding
operation without the prefix that cannot fail. These names do not
introduce conversion protocols. Implement each conversion direction
explicitly. [D73](decisions/08-runtime.md#current-d73) · [D77](decisions/08-runtime.md#current-d77)

A variant name visible from only one sum needs no qualifier.
If several visible sums share a name, the declared type of a function
result, parameter, binding or field selects the sum. That type also
applies inside `if` and `match` branches in the same position. Neighboring
expressions do not supply this type. Without an expected type, write
`Type.Variant`. An ambiguity diagnostic must name both sums and request
qualification. Omit parentheses for a variant without fields.
The diagnostic for ambiguity is `E_AMBIGUOUS_VARIANT`. [D478](decisions/02-types.md#current-d478)

### Option of a value-represented sum

`Option[S]` has its own presence tag and stores the `Some` payload inline
when the sum `S` is represented by value. Nesting preserves `None`,
`Some(None)`, and `Some(Some(s))` as distinct values. Reference-represented
`Option` follows the existing null-pointer optimization rules. Placement
and passing follow D488.
[D507](decisions/02-types.md#current-d507)

The examples of the decisions of this chapter write a named argument of an attribute as `name: value` ([D524](decisions/03-syntax.md#current-d524)); the Oracle refuses the former spelling with `=`.

### Static variant traversal

[D532](decisions/02-types.md#current-d532) extends D52 and D520. The specification is accepted for implementation and required for 0.1.20 by plan 424cd6c52. Traverse visible declarations in source order regardless of numeric tags. Imports and specializations preserve ownership and access. The descriptor v is scoped to the loop body. Read its name via `v.name`, attributes via `v.attrs`, and nested payload fields via `v.fields`. Only a unit variant supplies `v.value` of the enclosing sum type. Payload traversal describes the schema without constructing an instance. D531 record traversal is unchanged.

Section 4a is approved for Oracle 0.1.20. `Status.variants.require_unique { |v| v.menu.wire }` checks the keys of all accessible variants at compile time before UI filtering. Tuple keys compare component by component. A duplicate identifies both declarations.

<!-- nova-example: ../spec_tests/conformance/standalone/d532_conversions_example.nv -->

```nova
module standalone.d532_conversions_example

type Event enum
    | Empty
    | Message(str)
    | Point { left int, right int }

fn main() Io -> () {
    for v in Event.variants {
        println(v.name)
        for f in v.fields { println("field") }
    }
}
```

Expected output after implementation.

```text
Empty
Message
field
Point
field
field
```
