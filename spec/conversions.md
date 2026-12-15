# Type conversions

> The English and Russian editions carry equal authority.

## Numeric conversions

A typed numeric value retains its type. To use it in a position of
a different numeric type, write `as` or call a checked conversion
method. The rule also applies to operands. Unary minus accepts a
signed operand. [D405](decisions/02-types.md#current-d405) ·
[D491](decisions/02-types.md#current-d491)

An integer literal can take the expected type if it is exactly
representable. A fractional literal takes a floating-point type
with rounding. [Literal rules](syntax.md) ·
[D44](decisions/03-syntax.md#current-d44) · [D489](decisions/02-types.md#current-d489)

### Explicit numeric conversions

| Conversion | Result |
| --- | --- |
| Widen a signed integer to a wider signed type | Sign extension |
| Widen an unsigned integer to a type that can represent its range | Zero extension |
| Narrow an integer or reinterpret signedness | Read the low bits using the target type's width and signedness |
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

[Executable example](../spec_tests/conformance/standalone/spec_numeric_cast_example.nv).

## Parsing numbers and booleans

Call a conversion method on the source string. Integer methods such
as `to_int()`, `to_i64()` and `to_u32()` return `Result` with
`ParseIntError`. Give the radix with `radix:`. The default is 10.
Valid radices are 2 through 36. If a digit is invalid, the error is
`InvalidDigit { at int }`. The field `at` is the byte offset of the
digit. Out-of-range values return `AboveMax` or `BelowMin`.
[Integer parsing](../std/src/runtime/string/parse.nv) · [D325](decisions/04-effects.md#current-d325).

Use `to_f32()` or `to_f64()` to parse a decimal value. Both methods
accept an optional sign and exponent and use a decimal point. They
reject whitespace, digit separators, hexadecimal notation, `nan` and
`inf`. Each method rounds directly to its target type. If the
notation is malformed, `Malformed { at int }` reports the first
invalid byte offset. [Float parsing](../std/src/runtime/float_parse/door.nv).

Use `to_bool()` to parse the exact text `"true"` or `"false"`.
An empty string gives `ParseBoolError.Empty`. Any other spelling gives
`ParseBoolError.Invalid`. [Boolean parsing](../std/src/runtime/string/parse.nv).

## Formatting values as strings

Use `to_str()` to produce the string representation of a value. For
floating-point values, the shortest format produces a decimal value
that parses back to the same floating-point value.
[D410](decisions/03-syntax.md#current-d410) · [D475](decisions/02-types.md#current-d475).

Use `f64_shortest_decimal` from `std.runtime.fmt_buf` to obtain the
sign, shortest round-tripping decimal significand and base-10 exponent
for a custom formatter. It preserves the sign of zero and returns
`None` for NaN and infinities.

## `char`, `u8`, `[]u8` and `str`

### Strings and characters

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

[D54](decisions/03-syntax.md#current-d54) · [Implementation](../std/src/runtime/char.nv).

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

---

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

---

## Newtype and underlying type

`type Row int` declares a distinct type. For a typed value, use
the explicit constructor `Row(n)` or the cast `n as Row`. The
constructor accepts an underlying value. The cast `r as int`
extracts the representation. An alias `type Row alias int`
retains the identity of the underlying type.
[D52](decisions/02-types.md#current-d52) · [D54](decisions/03-syntax.md#current-d54)

With an expected type of `Row`, an untyped constant expression
follows the rules of the underlying type. Arithmetic on two
values of the same numeric newtype returns that type. A literal
operand takes the expected type under D489.
[D55](decisions/02-types.md#current-d55)

Under D52, the constructor rejects an argument of the same newtype
with `E_NEWTYPE_CTOR_SELF`. The Oracle deviation is tracked in
registry entry 1596.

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

## Numeric discriminants

Declare a sum type with the `enum` keyword under [D406](decisions/02-types.md#current-d406). In the declaration below, `as int` extracts the variant’s discriminant. To map an integer to a variant, use `match` and handle numbers with no corresponding variant.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_discriminant_example.nv -->

```nova
module standalone.spec_discriminant_example

type ErrorCode enum NotFound = 404 | InternalError = 500

fn main() Io -> () => println(ErrorCode.NotFound as int)
```

---

## Boolean conditions

Conditions in `if` and `while` and the operands of `&&` and `||`
have type `bool`. To test a number, use a comparison such as `n != 0`.

## Implicit conversion with `#coerce`

### Function pairs ([D429](decisions/02-types.md#current-d429))

To allow an implicit conversion, declare `#coerce` on a function
with one parameter and no effects. In a position with a known
expected type, write the input expression. If its type already
matches the expected type, the compiler leaves the expression
unchanged. Otherwise, the compiler inserts at most one conversion
per position. Each pair of types allows one declaration. The same
rules apply to generic functions. The `as` operator uses the
explicit conversion rules.

- A **view** method returns a read-only borrow without allocating. The position must accept a read-only value. For example, a `str` can supply a `ro []u8` through `str @bytes()`. To obtain owned bytes, call `s.bytes().clone()`. A position that requires ownership or mutable access rejects a view with `E_READONLY_COERCE`.
- A **finalize** method moves the result out of a `consume` receiver. For example, passing a `StringBuilder` where `str` is expected calls `@into_str()` and consumes the builder. This applies to arguments, typed bindings, fields, collection elements and returns. The ordinary rules for use after consumption and cleanup apply (D131).

### Conversion to a sum type ([D496](decisions/02-types.md#current-d496))

For an already typed value, declare `#coerce` on the target sum. An exact match with the sum type takes precedence. Otherwise, exactly one variant must accept the value through one parameter of that exact type after generic substitution. Numeric widening does not participate (D491). Use `Type.Variant(value)` to select a variant explicitly.

The literal exception in D55 allows scalar, collection, record and map literals in a position with a known expected type to wrap in a unique matching unary variant without the attribute. An already typed value inside a literal follows the normal wrapping rule. The same conditions apply in error channels (`throw`, `?`, `??`).

If two variants match, the choice is ambiguous. For a variant with
zero or multiple parameters, use an explicit constructor. Only one
implicit step is allowed per position. An implicit function conversion
cannot be followed by implicit wrapping in a variant. Wrapping calls
the constructor directly and has the same cost as an explicit call.

The attribute alone does not guarantee allocation-free wrapping.

On Oracle 0.1.15, `nova check` rejects `#coerce` on a sum declaration and can accept
a typed value without the attribute.
[Implementation limits](../docs/plans/296-conversions-coverage.md#d496)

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

### Option of a value-represented sum

`Option[S]` has its own presence tag and stores the `Some` payload inline
when the sum `S` is represented by value. Nesting preserves `None`,
`Some(None)`, and `Some(Some(s))` as distinct values. Reference-represented
`Option` follows the existing null-pointer optimization rules. Placement
and passing follow D488.
[D507](decisions/02-types.md#current-d507)
