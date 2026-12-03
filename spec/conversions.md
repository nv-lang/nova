---
source_rev: e5b206e36
source_date: 2026-07-26
---

> **Informative translation; the Russian text is normative.**
>
> Russian original (normative): [conversions.ru.md](conversions.ru.md)

# Nova — type conversions

A consolidated page of all conversion rules in one place. Full
D-decisions: [D54](decisions/03-syntax.md#d54) (`as`),
[D52](decisions/02-types.md#d52) (newtype/alias/sum),
[D325](decisions/04-effects.md#d325) (the unified fallible std contract),
[D410](decisions/03-syntax.md#d410) (the `to_str`/`bytes` family),
[D429](decisions/02-types.md#d429) (`#coerce` — zero-cost implicit),
[D430](decisions/04-effects.md#d430) (checked narrowing `to_*`).
`From`/`Into`/`TryFrom`/`TryInto` as **protocols** were retracted
2026-07-06 ([D73](decisions/08-runtime.md#d73)/[D77](decisions/08-runtime.md#d77)) —
details in the "`from`/`try_from` naming" section below.

---

## Conversion mechanisms

| Mechanism | When | Example |
|---|---|---|
| `as` | infallible numeric, newtype or sum conversion checked at compile time | `42 as f64`, `n as i16` |
| `.to_str()` | universal conversion of a value **to a string** (bare-`T` blanket + specializations) | `42.to_str()`, `bs.to_str()` |
| `T.from(v)` / `T.try_from(v)` | a concrete static constructor — a **naming convention**, NOT a protocol/auto-derive. Legal ONLY when the source is a **concept** rather than a carrier value: for a value the canon is a method on the source, `x.to_*()` (`nv-coding-style` §1а, 2026-07-09; lint `W_STATIC_CONVERSION`) | `Complex.from_polar(r, phi)` |
| `consume @into_TARGET()` | consuming ownership transfer (a concrete name on the source) | `sb.into_str()`, `wb.into_bytes()` |
| `#coerce` on a function | declarative **implicit** zero-cost conversion in a position with a known expected type (D429, view/finalize) | `w.write(s)` — `str` implicitly `.bytes()` |
| `#coerce` on a sum declaration | opt-in for direct wrapping under D496; constructor cost, not a zero-cost guarantee | the unique unary variant of the exact payload type |

> **Implicit coercion is a property of the POSITION, not of the value** (D429 R9/R10, owner 2026-09-10). In a position with a known expected type — a typed binding, an argument, a return — the bare value is the canonical form and the pair is inserted for you. Inside an expression there is no expected type, and the same operation is always written by its own name: `s.bytes().len()`, `sb.into_str().trim()`. `as` never invokes a `#coerce` pair (R10): `as` is the closed, spec-listed table of casts; a `#coerce` pair is user code. There is no third spelling by design.

**Important (2026-07-06 retraction, see below):** `.from(v)` / `.try_from(v)` —
this is a PAIR of concrete static methods on a concrete type, not a generic
`From[T]`/`TryFrom[T,E]` protocol. The compiler does **not** synthesize the
reverse form (`.into()`/`.try_into()`) automatically — the programmer writes
exactly what they declared. There is no "universal" `.into()` in the language
anymore.

---

## Numeric ↔ numeric

### A value never changes its numeric type by itself ([D491](decisions/02-types.md#d491), [D405](decisions/02-types.md#d405))

Every widening below happens because you wrote `as`. Nova does **not** pick the wider
type for you when two numeric types meet in one operation, and a typed value does not widen into a
position of another type either (a binding, an argument, a return, a field, a match arm) -- D491, owner 2026-10-02 — no "take the larger",
no integer promoted to float, no signed compared against unsigned. Mixed operands are
a compile error, and the conversion you meant is written down.

This is the rule C spent decades teaching everyone to fear: `u32(4294967295) ==
i32(-1)` is `true` in C, because the signed operand is converted to unsigned behind
your back. In Nova it does not compile.

The 2026-09-04 amendment states the rule by **category** rather than by listing
operators, after three doors were measured outside the original list: relational
operands of different signedness, an integer against a float, and negation of an
unsigned value. All three answered, and answered wrongly.

Two relaxations, and both are about **literals only**, where no second type exists to
disagree with:

- a float literal is accepted in a float position without `as` (`ro x f32 = 1.5`);
- an untyped literal adapts to the float operand beside it (`b + 1` where `b f64`),
  the way an untyped constant does in Go.

One rule stands behind both ([D489](decisions/02-types.md#d489)): **a literal takes the type of its
position when its exact value is representable there**, and the literal's form sets its kind. An
integer literal goes to any integer type within range and to a float when exact (`16777217` in
`f32` is `E_LIT_INEXACT`); a fractional one goes to floats only, so `2.0` in `int` is an error; a
character goes to `char` only, to a number through `as`. The rule holds in a `match` pattern and
in the second operand too (`x == 300` with `x u8` is an error).

A value of type `int` next to a value of type `f64` is still an error, literal or not.

**Belonging to one category is not permission to mix inside it.** Both `f32` and `f64`
are floats; `f32 < f64` is still an error. Both `i32` and `i64` are signed integers;
`i64 < i32` is still an error. The category decides which operators exist for a type,
not which pairs of types may meet. Every one of these is refused, and the conversion
you intend is written with `as`:

```nova
u32 == i32     // ошибка — разная знаковость
i64 < i32      // ошибка — разная ширина
f32 < f64      // ошибка — разная ширина, оба float
int < f64      // ошибка — целое против float
```

**Unary minus is defined for signed types only.** `-x` with an unsigned `x` is a compile
error, not a modular wrap (`-200u8` does not become `56`); what you mean is written
`-(x as i16)`.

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
[D54](decisions/03-syntax.md#d54) · [D129 and D130](decisions/02-types.md).

### Checked conversions

Use `to_<type>()` if you need to detect a value outside the target
integer range. The result is a `Result` with `RangeError.AboveMax`
or `RangeError.BelowMin`. When the source is floating point, the
operation truncates toward zero before checking the range. Positive
infinity gives `AboveMax`. Negative infinity and NaN give `BelowMin`.
[D430](decisions/04-effects.md#d430).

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
[Integer parsing](../std/src/runtime/string/parse.nv) · [D325](decisions/04-effects.md#d325).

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
[D410](decisions/03-syntax.md#d410) · [D475](decisions/02-types.md).

## Char / Byte / []byte / str

### char → str (UTF-8 encode)

| Via | Semantics |
|---|---|
| `c.to_str()` | infallible UTF-8 encode (1-4 bytes) — a specialization of the `to_str()` blanket, byte-identical to the former `str.from(char)` |

### str → char (single codepoint, fallible)

**Canon (Plan 232.1 T1, owner decision "add", 2026-07-26):**
`s.to_char()` parses EXACTLY one Unicode codepoint (not a byte — `"é".to_char()`
succeeds, even though `é` is 2 UTF-8 bytes). A receiver form on the source,
the same principle as `str @to_int()`.

| Via | Failure |
|---|---|
| `s.to_char() -> Result[char, ParseCharError]` | empty → `Err(Empty)`; >1 codepoint → `Err(TooManyChars)` |

```nova
assert("a".to_char() == Ok('a'))
assert("ab".to_char() == Err(TooManyChars))    // строгий отказ, не first-char silently
```

`type ParseCharError enum Empty | TooManyChars` (`std/runtime/string/parse.nv`)
— does **NOT** reuse `CharError` (see the "int → char" section below): that
domain is a codepoint outside the Unicode scalar value range/surrogates,
unreachable for str→char (the bytes of a `str` are already valid UTF-8, R-UTF8).

### Integer to character

Use `n.to_char()` to convert a Unicode scalar value. The method
returns `Result[char, CharError]`.

| Error | Condition |
| --- | --- |
| `CharError.BelowMin` | `n < 0` |
| `CharError.AboveMax` | `n > 0x10FFFF` |
| `CharError.Invalid` | `n` is in the surrogate range `0xD800..=0xDFFF` |

[D54](decisions/03-syntax.md#d54) · [Implementation](../std/src/runtime/char.nv).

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

    match (65).to_char() {
        Ok(c) => println(c.to_str())
        Err(_) => println("invalid code point")
    }

    match (0xD800).to_char() {
        Ok(_) => println("unexpected character")
        Err(CharError.Invalid) => println("invalid scalar")
        Err(_) => println("unexpected error")
    }
}
```

[Executable example](../spec_tests/conformance/standalone/spec_conversions_example.nv).

### char → byte (only if codepoint < 256, fallible)

This pair **stayed a static form** (did not migrate to a receiver) — the only
case where `try_` remained on the target type:

| Via | Failure |
|---|---|
| `c.to_u8() -> Result[u8, RangeError]` | codepoint > 0xFF (not Latin-1) — receiver form since 2026-09-05; `u8.try_from(c char)` retired (D54 amendment: a conversion between concrete types is a method on the source; a static on the target is for `Self`-constructors in protocols and `try_from` beside `from` only) |

**Exception:** `'A' as byte`, `'A' as int`, `'A' as u8` — allowed
for char literals (compile-time-known codepoint), see D54.

### []byte ↔ str — the unified `to_str` family (D325/174.1)

**Canon:** `[]u8` decode also goes through `to_str()` — a concrete
overload (arity/semantics of decode, not format) beats the bare-`T` blanket
by the "concrete beats generic" rule ([D84](decisions/10-overloading.md#d84)).
`str.try_from([]u8)` / the separate `str.from_bytes(...)` — historical
names, **withdrawn**, only the forms below are current:

| Form | Type | Semantics |
|---|---|---|
| `bs.to_str()` | `-> Result[str, Utf8Error]` | checked decode; `Utf8Error{byte_offset}` points at the first invalid byte |
| `bs.to_str_lossy()` | `-> str` | infallible, invalid sequences are replaced with a replacement character |
| `unsafe { bs.to_str_unchecked() }` | `-> str` | unchecked, the caller guarantees valid UTF-8 |
| `unsafe { bs.consume.into_str_unchecked() }` | `-> str` | as above, but a consuming zero-copy move of the buffer |

```nova
fn decode(bytes []u8) -> str =>
    match bytes.to_str() {
        Ok(s)                        => s
        Err(Utf8Error{byte_offset})  => "invalid UTF-8 at ${byte_offset}"
    }
```

**str → []byte** (view, infallible, zero-copy) — a bare view, not a
transformation: `s.bytes() -> ro []u8` ([D410](decisions/03-syntax.md#d410) —
`as_bytes` was renamed to `bytes`; this same name is the first declared
`#coerce` pair, see the "Zero-cost implicit conversions" section below).

---

## Bool ↔ everything

| From → To | Via | Semantics |
|---|---|---|
| `bool → int` | `as` | `true=1`, `false=0` |
| `bool → byte` / `bool → f64` | `as` | the same |
| `bool → str` | `b.to_str()` | `"true"` / `"false"` |
| **`int/byte/f64/etc → bool`** | **forbidden** | use `n != 0` |

```nova
ro s = true.to_str()           // "true"
ro n = 5
ro ok = if n != 0 { true } else { false }   // explicit != 0, не truthy-int
```

str → bool — see the TODO above (not found in std as of this revision).

---

## Newtype ↔ underlying

A newtype (`type X Y`, without `alias`, [D52](decisions/02-types.md#d52)) —
a type **separate** from the source; conversion is an explicit `as` (identity,
same C-repr). This differs from `alias` (`type X alias Y`) — there `X` and `Y`
are interchangeable **without any cast** (not a separate type).

| Via | Semantics |
|---|---|
| `n as MyNewtype` | identity (same C representation) |
| `nt as int` | identity |

```nova
type UserId int
ro u UserId = 42 as UserId
ro n int = u as int            // 42
```

**The implicit half and its boundary (D55 amend, 2026-08-21).** At a position
with an explicit expected type a newtype wraps itself -- but for an UNTYPED
CONSTANT only. A typed variable needs the explicit form; the boundary is Go's,
which D52 cites when recommending the form.

```nova
type Row int
ro a Row = 100                 // ok -- a constant
ro b Row = 40 + 60             // ok -- constant arithmetic
ro n = 100
ro c Row = n                   // ERROR E7301 -- a typed variable
ro d Row = Row(n)              // ok
ro e Row = n as Row            // ok
ro g Row = Row(d)              // ERROR E_NEWTYPE_CTOR_SELF -- d is already Row
```

> **Refined 2026-11-30 (spec desync hunt of 2026-11-30, registry 221.1 No.2108):** the example follows
> [D52](decisions/02-types.md#d52) -- `Row(d)` with `d Row` is an error `E_NEWTYPE_CTOR_SELF`.
> Carrier caveat: as of 2026-10-02 the Oracle accepts the construct as an identity -- an open
> deviation of the compiler from the norm (registry 221.1 No.1596); the norm does not change.

**Sums follow [D496](decisions/02-types.md#d496) (owner's normative decision of 2026-11-18, not yet implemented).**
`#coerce` annotates the target sum declaration, not a variant or a pair.

| Source | Implicit wrapping into the expected sum |
|---|---|
| Already typed value (variable, call, field) | Only with `#coerce` on the target sum and exactly one matching variant with exactly one parameter of the source's exact type after generic substitution |
| Literal (scalar or collection, record/map) | The D55 exception remains independent of the attribute; sum-wrap still requires unary arity and an unambiguous variant |

A literal container, including `ro v JsonValue = {name: "Jon", age: 45}`, does not permit
lifting a nested already typed variable into a strict sum. Two matching unary variants are
ambiguous; variants with 0 or 2+ parameters require an explicit `Type.Variant`.
Exact type wins before wrapping: an existing `Sum` is not wrapped into itself. No new numeric widening
(D491) or coercion chains (D429 R4, one step) are introduced. The `throw`/`?`/`??` channels obey the same
conditions, not general sum-widening: std must annotate target sums or use explicit constructors.
Other type, effect and ownership requirements remain; the semantics of `as` are not extended.
The newtype rule above is unchanged: its former softness requires a FUNCTION
[`#coerce`](decisions/02-types.md#d429) pair within that mechanism's limits, not an attribute on the newtype.

**A variant constructor is judged against the expected instance (D55 amend,
2026-10-01).** The payload is checked against the variant's field in the
INSTANCE the position expects, its arity against the declaration, and a
constructor with no type source at all is refused rather than given a default:

```nova
fn bad() -> Option[str] => Some(1)   // ERROR E7301 -- Option[int] is not Option[str]
ro p = Some(1, 2)                    // ERROR E_VARIANT_CTOR_ARITY
ro q = None                          // ERROR E_VARIANT_CTOR_UNTYPED -- annotate it
ro r Option[str] = None              // ok
ro s = Some(1)                       // ok -- Option[int], from the payload
```

**Operators on a newtype stay inside the newtype ([D52](decisions/02-types.md#d52) amend,
2026-09-04).** Arithmetic and comparison are defined between two values of the *same*
newtype (plus a literal, which adapts); the arithmetic result is that newtype, a
comparison is `bool`. Two different newtypes over the same representation, or a newtype
against a value of the representation, do not meet in an operator — the conversion is
written with `as`. This is Go's rule for `type FnRow int`, and it is what makes typed
indices worth having: `row_id == ty_id` must not compile.

```nova
type FnRow int
type TyId int
ro a = 1 as FnRow
ro t = 1 as TyId
ro n = 1
a + 1              // ok — литерал адаптируется, результат FnRow
a == t             // ошибка — разные newtype
a + n              // ошибка — newtype против типизированного int; пишется (a as int) + n
```

---

## Sum-variant ↔ int (discriminant)

A sum type requires the `enum` marker after the name ([D406](decisions/02-types.md#d406),
2026-07-01 — the old syntax with a leading `|` without `enum` is revoked):

```nova
type ErrorCode enum NotFound = 404 | InternalError = 500
ro code = NotFound as int      // 404
```

`int → Sum` via `as` is **forbidden** (a number may not hit any variant).
Use pattern matching.

---

## Strict if cond:bool / while cond:bool

`if cond`, `while cond`, `cond1 && cond2`, `cond1 || cond2` —
**cond must be `bool`**. Truthy-int (`if a` where `a: int`)
is forbidden.

```nova
ro n int = 5
if n { ... }                    // ❌ compile error
if n != 0 { ... }               // ✅
```

**Precedents:** Rust, Swift, Kotlin — all require bool. Python/C/JS —
truthy, a known bug-class.

---

## Zero-cost implicit conversions — `#coerce` ([D429](decisions/02-types.md#d429), Plan 214/214.1)

This section covers FUNCTION pairs view/finalize only; their constraints are unchanged.
The SUM attribute in [D496](decisions/02-types.md#d496) is a different carrier, enabling
a built-in constructor, not a new pair function; D429 R11 still forbids duplicate function pairs.
Sum-wrap cost follows D477/D488 and plan 172.14, with no guarantee of stack placement or zero
allocations. This does not remove the zero-cost guarantees of view/finalize below.

Separately from the explicit mechanisms above — the declarative `#coerce`
attribute on a **unary** function declares an **implicit** conversion `I → O`,
inserted by the compiler in positions with a known expected type (call-arg,
`ro`/`mut` with an annotation, return, collection element) — WITHOUT an
explicit call on site:

The form is shown on a fresh example (`str @bytes()`/`StringBuilder @into_str()` —
pairs already declared in std; showing them again here would mean a
declaration conflict):

```nova
type Meters { ro raw f64 }
type Boxed consume { ro payload int }

#coerce
fn Meters @value() -> ro f64 => @raw            // view — Meters → ro f64

#coerce
fn Boxed consume @unbox() -> int => @payload    // finalize — потребляющий move
```

The call-site canon is a **bare value**, not an explicit call. The real std
pair `str @bytes() -> ro []u8` kicks in automatically where the position
expects `[]u8` and a `str` is on hand:

```nova
import std.runtime.write_buffer.{WriteBuffer}

fn write_greeting(mut wb WriteBuffer, s str) -> () =>
    wb.write_bytes(s)   // s неявно .bytes() — не пишем это руками
```

Any `str` expression passes this way — a literal, a variable, a call result
(owner's decision 2026-10-01, D55 amendment): the pair is a zero-copy `ro []u8`
view, so it does not apply where a mutable `mut []u8` is required.

**Amendment 2026-10-01 (owner's decision, #1480, option (a)): read-only positions only.**
The view also does not apply where the value is OWNED and may later become mutable —
a return `-> []u8`, an element of `[][]u8`, a record field `f []u8`: a `mut` binding of
such a value would write into the string's own bytes. There the explicit
`s.bytes().clone()` is required, otherwise `E_READONLY_COERCE`. The coercion positions
are a default (`ro`) parameter, a `ro` binding annotated `[]u8`, and any position typed
`ro []u8` (`-> ro []u8`, `[]ro []u8`, `f ro []u8`). The rule holds for every view pair
of D429, not only `str`.

Two "lanes", both guaranteed zero-cost:
- **view** — a non-`consume` method with a `ro` return (a borrow, no allocation);
- **finalize** — a `consume` method with an owning return (a move; the receiver
  is discharged at the insertion point; use-after — an ordinary linearity
  compile error).

Rules (see D429 in full): exactly one declaration per pair `(I, O)`;
one level (chains are NOT unfolded, coercions do not compose with each other
or with a single-wrapper — a conflict is an error, not a silent choice);
exact-match always beats coercion; a `#coerce` function must be effect-free.
The first declarations in std: `str @bytes() -> ro []u8`, `StringBuilder consume
@into_str() -> str`, `WriteBuffer consume @into_bytes() -> []u8`. The mechanism
also works for generic patterns (`Json[T] @data() -> T`, bound removal in
Plan 214.1, 2026-07-24).

`as` does **not** engage `#coerce` (D429 R10) — `as` remains a closed,
documented-in-spec set of conversions; `#coerce` is an open user registry;
mixing the two would give a third door to one pair.

**Amendment (#520, 2026-08-09):** the finalize lane — consumption EVERYWHERE, not
only in an explicit call. `ro s str = sb` (an annotated `let`), `Rec { s: sb }` (a
record-literal field), `h.accept(sb)` (a method argument) and `[sb]` under an
annotated `let` discharge `sb`'s obligation exactly like an explicit
`sb.into_str()` — using `sb` after ANY of these forms is caught by the same
use-after-consume (D131), and a type with `@cleanup` gets no second automatic call
on scope exit. Return and a free-function call argument already worked this way
before the amendment; detail — [D429 amendment](decisions/02-types.md#d429).

---

## Names for conversions and constructors

For a conversion of an existing value, define a method on the source
type. Use `to_<target>()` for a conversion that leaves ownership with
the caller. If conversion can fail, return `Result`. Use a specific
`into_<target>()` method with a `consume` receiver for a conversion
that takes ownership. [D325](decisions/04-effects.md#d325) ·
[D410](decisions/03-syntax.md#d410)

Use names such as `from_polar` for construction from a representation
described by several values. Use `Type.new(...)` as the ordinary
constructor. Use the prefix `try_` only when there is a corresponding
operation without the prefix that cannot fail. These names do not
introduce conversion protocols. Implement each conversion direction
explicitly. [D73](decisions/08-runtime.md#d73) · [D77](decisions/08-runtime.md#d77)

## References

- [03-syntax.md → D54](decisions/03-syntax.md#d54) — the `as` operator
- [03-syntax.md → D44](decisions/03-syntax.md#d44) — numeric literals
- [03-syntax.md → D410](decisions/03-syntax.md#d410) — the `to_str`/`bytes`/`into_*` name family
- [02-types.md → D52](decisions/02-types.md#d52) — newtype/alias/sum declarations
- [02-types.md → D406](decisions/02-types.md#d406) — the `enum` marker of a sum type
- [02-types.md → D429](decisions/02-types.md#d429) — `#coerce` (zero-cost implicit view/finalize)
- [04-effects.md → D430](decisions/04-effects.md#d430) — checked narrowing `to_*`
- [04-effects.md → D325](decisions/04-effects.md#d325) — the unified fallible std contract (Result-everywhere)
- [08-runtime.md → D73](decisions/08-runtime.md#d73) — `From`/`Into` (⛔ protocol retracted 2026-07-06)
- [08-runtime.md → D77](decisions/08-runtime.md#d77) — `TryFrom`/`TryInto` (⛔ protocol retracted 2026-07-06)
