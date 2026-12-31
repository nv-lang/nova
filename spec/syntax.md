# Language basics and syntax

> The English and Russian editions carry equal authority.

[Specification contents](nova-spec.md)

Read the first program, then follow how expressions, names and control flow fit together.

<a id="minimal-examples"></a>

## Your first program

Let’s print a greeting in the console. You can use the console to enter
text and read the program’s responses.

A **function** is a part of a program you can call. Nova starts by running
the function called `main`. To print a line, `main` calls `println`.
The name `Io` in the declaration of `main` tells you that the function
can read from or write to the console.

<!-- nova-example: ../spec_tests/conformance/standalone/greeting.nv -->

```nova
module standalone.greeting

fn main() Io -> () {
    println("Привет, мир!")
}
```

The program prints one line. The Russian greeting means “Hello, world!”

```text
Привет, мир!
```

| Notation | Meaning |
| --- | --- |
| `module standalone.greeting` | A module groups related declarations. This example belongs to the module named `standalone.greeting`. |
| `fn main` | The keyword `fn` declares a function. Its name is `main`. |
| `()` after `main` | The parentheses enclose the function’s parameters. In this example, `main` has no parameters. |
| `Io` | The function can use console input and output. |
| `-> ()` | The function returns no data to its caller. |
| `{ }` | The braces enclose the instructions that run when the function is called. |
| `println("Привет, мир!")` | Print the text between the quotes and start a new line. |

**Why declare `Io`?**

Printing a line changes what you see in the console. Nova groups
operations such as reading and printing text under a name. Such a group
is called an **effect**. The effect for console input and output is
`Io`, short for *input/output*.

By reading `fn main() Io -> ()` you can tell that `main` may use the
console even before you read its instructions. See [Effects](effects.md)
for other effects and how to handle them.

<a id="names-values-and-arithmetic"></a>

## Variables

A **variable** stores a value under a name. For example, `price` can store
the price of one notebook and `count` the number of notebooks.

When you declare a variable, choose whether you can assign it a new value.

- `ro` (read-only) lets you read the value. You cannot assign the variable
  another value.
- `mut` (mutable) lets you read the value and assign a new one.

A notebook costs 7 rubles. The price stays fixed, so declare `ro price`.
The buyer starts with five notebooks and adds one, so declare `mut count`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_bindings_example.nv -->

```nova
module standalone.spec_bindings_example

fn main() Io -> () {
    ro price = 7
    mut count = 5
    count += 1
    println(price * count)
}
```

The program prints one line.

```text
42
```

The `=` in a declaration sets the initial value. The statement
`count += 1` means `count = count + 1`. Now `count` is `6` and `price`
is still `7`. The program multiplies them and prints `42`.

Use `ro` when you only need to read a variable. If you change `mut count`
to `ro count`, the compiler rejects `count += 1` with
[`E_LOCAL_NOT_MUT`](../spec_tests/conformance/neg/spec_bindings_readonly_neg.nv).

## Passing a number to a function

Let’s write a function called `double` that takes an integer and returns
twice its value. An integer is a whole number, such as `21`. In Nova
the type `int` tells you that a value is an integer.

In `double(21)`, the value `21` is the **argument** you pass to the
function. Inside the function, the **parameter** `x` names that value.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_hello_example.nv -->

```nova
module standalone.spec_hello_example

fn double(x int) -> int => x * 2

fn main() Io -> () {
    println("hello")
    println(double(21))
}
```

The program prints these lines.

```text
hello
42
```

Read the declaration of `double` from left to right.

- `x int` declares an integer parameter named `x`.
- `-> int` says the function returns an integer.
- `=> x * 2` gives the expression that computes the result.

The function
`double` only multiplies numbers, so it needs no `Io`. The function
`main` prints the result, so it declares `Io`.

## Choosing a branch with `if` and `else`

An `if` condition has type `bool`. Its two possible values are `true` and `false`. If it is true, the first block runs. Otherwise the optional `else` block runs. Here `12 >= 7` is true, so the program prints `enough`. Set `balance` to `5` to get `short`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_branch_example.nv -->

```nova
module standalone.spec_branch_example

fn main() Io -> () {
    ro balance = 12
    ro price = 7
    if balance >= price {
        println("enough")
    } else {
        println("short")
    }
}
```

The program prints one line.

```text
enough
```

### Checking several conditions with `else if`

If the first condition is false, use `else if` to check another one.
You can repeat `else if`. The program checks conditions in order and runs
only the first block whose condition is true. If all conditions are false,
the final `else` block runs if present.

The price is `7`. We call `pay` three times. With `5` we are short (`short`),
with `7` we have the exact amount (`exact`), and with `12` we get change (`change`).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_else_if_example.nv -->

```nova
module standalone.spec_else_if_example

fn pay(balance int) Io -> () {
    ro price = 7
    if balance < price {
        println("short")
    } else if balance == price {
        println("exact")
    } else {
        println("change")
    }
}

fn main() Io -> () {
    pay(5)
    pay(7)
    pay(12)
}
```

The program prints three lines.

```text
short
exact
change
```

## `for`, `while`, and `loop`

Use `for` to visit each element, `while` to repeat while a condition holds and `loop` to repeat until an explicit exit. Here `for` sums three numbers to get `6`. The next two loops reduce the total to `3` and then `2`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_loops_example.nv -->

```nova
module standalone.spec_loops_example

fn main() Io -> () {
    mut total = 0
    for n in [1, 2, 3] {
        total += n
    }
    println(total)
    while total > 3 {
        total -= 1
    }
    println(total)
    loop {
        total -= 1
        if total == 2 { break }
    }
    println(total)
}
```

The program prints these lines.

```text
6
3
2
```

`continue` skips the rest of the current iteration. `break` exits the loop. This program skips 2 and stops at 4, printing `1` and `3`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_steps_example.nv -->

```nova
module standalone.spec_steps_example

fn main() Io -> () {
    for n in [1, 2, 3, 4] {
        if n == 2 { continue }
        if n == 4 { break }
        println(n)
    }
}
```

The program prints these lines.

```text
1
3
```

In `for pattern in expr`, the expression after `in` is evaluated once
before iteration (D58). The pattern must match every element. Tuple and
record patterns are allowed. Use `..` for a partial record pattern.
Each iteration creates new variables. They are read-only by default.
Use `mut` to allow reassignment (D32, D33).

You can specify a type after a name (D486). For example, in
`for n int in numbers` the compiler checks that the elements of `numbers`
have type `int`. When iterating over pairs, you can specify the type of
one component. In `for (a int, b) in pairs` the compiler checks the type
of the first component of each pair.

> **Nova Oracle limitation.** The compiler does not yet accept `(a int, b)` in a
> `for` header. Use `for (a, b) in pairs`. The compiler infers the types of `a` and
> `b` from the elements of `pairs`.

### Getting a value from `loop`

Under [D485](decisions/03-syntax.md#current-d485), `break expression`
exits the nearest loop and makes the expression's result the value of
the entire `loop`. For example, `ro answer = loop { break 6 * 7 }`
sets `answer` to `42`.

Find the first positive integer whose square exceeds `50`. In
`ro first = loop { … }`, we can exit with `break n`. Then `first`
gets `8` because `7 * 7 = 49` and `8 * 8 = 64`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_loop_result_example.nv -->

```nova
module standalone.spec_loop_result_example

fn main() Io -> () {
    mut n = 0
    ro first = loop {
        n += 1
        if n * n > 50 { break n }
    }
    println(first)
}
```

The program prints one line.

```text
8
```

Write the expression on the same line as `break`. A line ending with
`break` supplies no value. Only `loop` allows a value. In `for` and
`while` a value raises `E_BREAK_VALUE_OUTSIDE_LOOP_EXPR` even inside
an enclosing `loop`. A `while` loop has no `else`. The `continue`
statement never takes a value. Both `break` and `continue` themselves
have type `never` (D25).

Use a value-producing loop wherever an `if` expression can appear,
including an initializer, an argument, an operand or a function’s
final expression. The expected type applies to the values of the exits.
For example, in `ro a u8 = loop { break 1 }` the literal has type `u8`.
Transferring a value from a variable declared with `consume` through `break` transfers
ownership out of the loop under the same rules as returning it from a function.

A `loop` with no `break` targeting it has type `never`. With only bare
exits it has type `()`. With value exits it has the common type of
their expressions, as for `match` arms. Mixing bare and value exits
raises `E_LOOP_BREAK_MIXED`. Incompatible values raise
`E_LOOP_BREAK_TYPE_MISMATCH`. The diagnostic points to both `break`
expressions so you can compare their result types.

### Matching in a condition

A sensor can report zero degrees or send no reading at all.
How can we tell zero apart from a missing reading?

The Nova standard library provides `Option` without an import.
Here is a simplified version of [its declaration](../std/src/prelude/core.nv#L32).

> `type Option[T] enum Some(T) | None`

- `type Option` declares a type named `Option`.
- `T` in square brackets stands for a type we choose. It can be an integer,
  a string or another type.
- `enum` lists the possible variants. Read `|` as “or”. `Option` has two
  variants. `Some(T)` holds one value of type `T`, and `None` means there
  is no value.

The sensor reports integers. We choose `int` for `T` and write
`Option[int]`. Now `Some(T)` tells us that `Some` holds an integer.
The square brackets specify the **type**. The parentheses after `Some`
enclose the **actual value**.

- `Some(7)` means the sensor reported seven degrees.
- `Some(0)` means the sensor reported zero degrees.
- `None` means there is no reading.

In `ro item Option[int] = Some(7)`, the variable is named `item`,
its type is `Option[int]`, and its initial value is `Some(7)`.
Print the number only if it is present and greater than zero.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_if_some_example.nv -->

```nova
module standalone.spec_if_some_example

fn main() Io -> () {
    ro item Option[int] = Some(7)
    if Some(value) = item && value > 0 {
        println(value)
    }
}
```

The program prints one line.

```text
7
```

In `if Some(value) = item`, `Some(value)` is a **pattern**.
When `item` holds `Some(7)`, the pattern matches and the variable `value`
gets the number `7`. The program then checks the condition after `&&`
(“and”) to see whether `value` is greater than zero.

With `Some(0)`, the number is present but `0 > 0` is `false`.
With `None`, the pattern does not match, so the program skips the
comparison. In both cases the program prints nothing.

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

The program prints these lines.

```text
3
7
0
1
```

## Pattern matching

A `match` expression selects the first matching arm. The wildcard `_` accepts any remaining value. Here the second arm matches, so the result is `weekend`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_match_example.nv -->

```nova
module standalone.spec_match_example

fn main() Io -> () {
    ro day = 7
    ro kind = match day {
        6 => "weekend"
        7 => "weekend"
        _ => "weekday"
    }
    println(kind)
}
```

The program prints one line.

```text
weekend
```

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
elements as `rest` of type `[]T`.

> **Nova Oracle limitation.** The compiler can accept `[.., x, ..]`. Use only one
> `..`.

A declaration that unpacks a record evaluates its source once (D411).
In `ro { x: rx, y, .. } = p`, the names are `rx` and `y`.
Nest braces to destructure a field. At each level, include `..` if
you omit fields. Value fields are copied and references remain shared.
Use `mut` instead of `ro` for mutable variables.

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

> **Nova Oracle limitation.** For `Pair(a, b) | Swap(b, a)`, matching `Swap(1, 2)`
> can give `12` instead of `21` for `a * 10 + b`. Use separate arms.

| Position | Restrictions |
|---|---|
| Binding or `for` header | The pattern must match every possible input value of the type. |
| `match` arm | All forms in the table are available. |
| `if` or `while` condition | A single name requires `ro` or `mut`. Literals, alternatives, and a standalone `_` are rejected. |

Position restrictions apply at every depth. A condition can
declare a single variable with `if ro name = expr`. For a variable
inside a pattern, put the mode on the name, as in
`Some(mut value)` or `Some(consume value)`. An annotation on a
name checks its type. Use `..` to skip fields or elements.

In variable declarations and `for` headers, literals, variant constructors, array
patterns and alternatives are invalid even in nested positions
(`E_REFUTABLE_BINDING`). Destructure records and named tuples by field
name in braces and positional tuples in parentheses. Omitting elements
requires `..` in records, tuples and arrays.

The mode before a pattern applies to each name that has no mode of its
own. In `ro (mut a, b) = pair`, you can change `a` but only read `b`. In a condition, a mode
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
`match consume @field` transfers ownership to the variables in the selected arm and
consumes the source. Mark an owned linear payload with `consume`.
D157 permits omission for a single forced transfer in the arm tail,
a `return`, a sum variant constructor or a record literal. An ordinary
function or method call, a capture, a borrow, a second use or `?`
does not qualify.

Neither `_` nor a name such as `_x` may discard a linear value.
A name starting with `_` cannot be read. The prefixes `_nv_`, `_nova_`,
`_at_` and `__` are reserved even when naming the rest of a sequence or using field shorthand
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

The program prints these lines.

```text
first=7
second=9
no positive value
```

### Record literals and patterns

In a record or record variant literal, write each field once. `x`, `@x` and `x: expr` all initialize the same field. Each repetition reports `E_RECORD_LITERAL_DUPLICATE` and points to the first initializer. Nested literals have independent fields. [D60](decisions/03-syntax.md#current-d60)

When a field and its source variable share a name, write that name
once. Shorthand can appear alongside explicit fields, as in
`Entry { key, value, source: "example" }` (D52).

Each field name in the declaration must be unique.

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

The program prints one line.

```text
alice: 42
```

## Typed source blocks

[D526](decisions/03-syntax.md#current-d526) preserves the source text as
specified by [D513](decisions/03-syntax.md#current-d513). The blocks `js!`,
`css!` and `html!` produce `JsCode`, `CssCode` and `HtmlCode`, respectively.
Call `.source()` to get the text as a string.

Casting a string to one of these types with `as` gives `E_CODE_LITERAL_CAST`.
The types come from `std.prelude.core` through `std.prelude` (D26, D366, D371).
With `#no_prelude`, a code literal gives `E_UNKNOWN_TYPE` even if a local
type has the same name.

<!-- nova-example: ../spec_tests/conformance/standalone/d526_typed_blocks.nv -->

```nova
module standalone.d526_typed_blocks

fn main() Io -> () {
    ro script JsCode = js! {
        alert(1)
    }
    ro style CssCode = css! {
        a { color: red }
    }
    ro markup HtmlCode = html! {
        <b>Hello</b>
    }
    assert(script.source() == "        alert(1)\n")
    assert(style.source() == "        a { color: red }\n")
    assert(markup.source() == "        <b>Hello</b>\n")
    println("typed ok")
}
```

```text
typed ok
```

Write `js! {` with no space before `!`. After `{`, put only spaces up to the
end of the line. Start the body on the next line. The compiler does not parse
the body: `${…}`, a backtick and a backslash are text, and the indentation
stays in the value.

A line that starts with `}` closes the block when its indentation equals the
indentation of the line that holds `js! {`. Each body line must be indented
deeper. A tab in the indentation of any line of the block is an error.
The line endings `\r\n` become `\n`.

The block is an expression. Tokens may precede `js! {` on its line and follow
`}` on the closing line, as in a call argument.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_js_block_example.nv -->

```nova
module standalone.spec_js_block_example

fn wrap(code str, n int) -> str => "${n}:${code}"

fn main() Io -> () {
    ro a = 1
    ro script = js! {
      const t = `${a} / ${`x`}`
      if (a) {
        b()
      }
    }
    println(script.source().byte_len())
    println(wrap(js! {
      return n
    }.source(), 2))
}
```

```text
67
2:      return n
```

## Separators

A semicolon separates two statements on one line. The expression after `+` continues on the next line. Both forms of `match` select the arm for 3. The output is `three yes`.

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

The program prints one line.

```text
three yes
```

| Construct | Across lines | On one line |
|---|---|---|
| Statements | Newline | `;` |
| `match` arms | Newline | `,` |
| Record literal fields, arguments, imports, and array elements | `,` | `,` |

Spaces alone cannot separate statements or `match` arms. A semicolon
between arms is invalid. When newlines separate arms, omit commas,
including after the last arm. Argument lists, record literal fields
and element lists allow a trailing comma.
In the head of `if` and in the scrutinee of `match`, `Name {}` is not a form:
the brace belongs to the construct and the result is `E_STMT_SEP_MISSING`.
An empty `match 1 {}` is `E_MATCH_NON_EXHAUSTIVE`, the completeness of `match`.
[D521](decisions/02-types.md#current-d521)
[D452](decisions/03-syntax.md#current-d452)

An unfinished expression continues across a newline, including after
a comma in a list. Put a binary operator at the end of the line.
The logical operators `&&` and `||` can also start the next line.
A leading `+` is unary. A newline before a method call starting with
`.`, a propagation operator `?`, `else` or `else if` continues the
preceding expression.
[D49](decisions/03-syntax.md#current-d49)

> **Nova Oracle limitation.** The compiler rejects a leading `+` in a separate
> expression. When splitting a sum across lines, keep `+` after the first operand.

## Numeric literals

The hexadecimal integer `0xC8` represents `200`. Underscores group digits without changing the value. The four lines of output are `200`, `true`, `16777216` and `5`.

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

The program prints these lines.

```text
200
true
16777216
5
```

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
`u8`.

> **Nova Oracle limitation.** The compiler may need the element type at `Vec.new()`
> even if `v.push(42)` follows. Write `Vec[int].new()`.

An integer literal cannot supply a pointer implicitly. D227 specifies `E_LIT_PTR_NO_COERCE` for `ro p *() = 0`. Use `None` for an absent pointer of type `Option[*T]`.

> **Nova Oracle limitation.** The compiler may report `E7301` instead.

<a id="rebinding-a-name"></a>

## Assignment and redeclaration

Assigning a reference to a heap record shares that record. For an independent copy of a type implementing `Clone`, use `x.clone()`. Changing a nested field in the copy leaves the original unchanged ([D26](decisions/08-runtime.md#current-d26)).

Cloning a `str` copies its handle and shares the immutable bytes, even inside a record. Mutable buffers are copied independently.

An assignment changes the value of an existing variable. A declaration
creates a new variable, even if it uses the same name.

In this example, `count += 1` changes the original variable.
Inside the `if` block, `ro price = price + 1` declares a second variable
named `price`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_assignment_example.nv -->

```nova
module standalone.spec_assignment_example

fn main() Io -> () {
    mut count = 7
    count += 1
    println(count)

    ro price = 7
    if count > 0 {
        ro price = price + 1
        println(price)
    }
    println(price)
}
```

The program prints these lines.

```text
8
8
7
```

The first
`8` is the updated count. To calculate the inner price, Nova reads the
outer price, `7`, and adds one. Outside the block, `price` still means
the original variable.

The association between a name and what it refers to is a **binding**.
The inner declaration creates a new binding for `price`. The assignment
to `count` keeps the same binding.

You can also declare a name again in the same block. Here the second
declaration uses `7` to compute `8`. The third inserts `8` into a string
using `${value}`.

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

The program prints one line.

```text
count=8
```

When you redeclare a name with `ro`, `mut` or `consume`, Nova evaluates
the right-hand side first. The name still refers to the previous variable
there. Nova then creates a new binding. The type and access mode can
change. In the example above, `value` first names an integer and then a string.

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

> **Nova Oracle limitation.** This warning may be missing.

## String interpolation — `"... ${expr} ..."`

Inside double quotes, `${...}` inserts the value of an expression.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_interpolate_example.nv -->

```nova
module standalone.spec_interpolate_example

fn main() Io -> () {
    ro name = "Ada"
    ro score = 40
    println("${name}: ${score + 2}")
}
```

The program prints one line.

```text
Ada: 42
```

In an ordinary string, `${expr}` uses `Display` and `${expr:?}` uses
`Debug`. Primitives support both. To derive both for a record, use
`#impl(Display + Debug)`. Specify at least one protocol in `#impl`
and separate names with `+`. The derived display lists field values
in declaration order, as in `Point(1, 2)`. Debug includes their names,
as in `Point { x: 1, y: 2 }`. The alternate form `${p:#?}` requests
multiline debug output. [D186](decisions/02-types.md#current-d186) · D229

> **Nova Oracle limitation.** A derived formatter for a record may print a single
> line even in multiline mode.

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

The program prints these lines.

```text
point: Point(1, 2)
literal: ${p}
é
```

To customize output, implement `@display(mut f Fmt)` or
`@debug(mut f Fmt)`. An explicit implementation overrides the derived
method. The formatter combines byte output through `Write` with access
to the format options. Use `f.kind()` to inspect the requested format,
`f.alternate()` to test `#` and `f.pad(bytes)` to apply padding once.
Once the formatter has applied padding, the caller must not pad again.
Precision does not automatically truncate these
values. A custom formatter can read `f.precision()`.

> **Nova Oracle limitation.** The compiler always applies outer padding to composite
> and user-defined values.

D374 · D419 → [D422](decisions/02-types.md#current-d422)

For protocol and method names and when `E_PROTOCOL_RENAMED` applies, see [D237](decisions/02-types.md#current-d237).

For a nongeneric record, sum, named tuple or newtype with no applicable
formatting method, derivation or conversion, plain `${x}` raises
`E_INTERP_NO_DISPLAY` and plain `${x:?}` raises
`E_DEBUG_PRINTABLE_NOT_IMPLEMENTED`.
For a richer specification such as `${x:#?}`, a missing `Debug`
implementation raises `E_BAD_FORMAT_SPEC` during the build.

### Format options

Put the format after a colon. Here `04` pads the integer to four digits with zeros. The precision `.2` gives two decimal places. The output is `0042` followed by `2.50`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_format_example.nv -->

```nova
module standalone.spec_format_example

fn main() Io -> () {
    ro number = 42
    ro price = 2.5
    println("${number:04}")
    println("${price:.2}")
}
```

The program prints these lines.

```text
0042
2.50
```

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

## Template literals

Backticks delimit a template. The first call prints `items: 3`. The second prints `one` and `two` on separate lines, without the indentation used in the source.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_template_example.nv -->

```nova
module standalone.spec_template_example

fn main() Io -> () {
    ro count = 3
    println(`items: ${count}`)
    println(`
        one
        two`)
}
```

The program prints these lines.

```text
items: 3
one
two
```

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

### Tagged templates

The function name before the opening backtick is the tag. The compiler calls this function with two arguments.
The first argument, `parts []str`, contains the text segments.
The second, `args []T`, contains the evaluated `${expr}` values.
There is one more segment than there are values. The function
determines the result type. [D48](decisions/03-syntax.md#current-d48)

Here `describe` receives the two strings `"count="` and `"."` in `parts` and the integer `7` in `args`. It puts brackets around the number and returns `count=[7].`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_tag_example.nv -->

```nova
module standalone.spec_tag_example

fn describe(parts []str, args []int) -> str =>
    "${parts[0]}[${args[0]}]${parts[1]}"

fn main() Io -> () {
    ro count = 7
    println(describe`count=${count}.`)
}
```

The program prints one line.

```text
count=[7].
```

## Byte literals and embedded files

Each pair of hexadecimal digits gives one byte. The program prints the length `4`, the first byte `222` (hexadecimal `DE`) and the empty length `0`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_bytes_example.nv -->

```nova
module standalone.spec_bytes_example

fn main() Io -> () {
    ro bytes = x"de ad_be ef"
    ro empty = x""
    println(bytes.len())
    println(bytes[0])
    println(empty.len())
}
```

The program prints these lines.

```text
4
222
0
```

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

Compare the three literals. The tag formats the number, the untagged template keeps the backslash in the path, and the byte literal holds four bytes.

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

The program prints these lines.

```text
count=[7].
path: C:\new
4
```

## Embedding files and directories

For these three examples, put [hello.txt](../spec_tests/conformance/standalone/spec_example_assets/hello.txt) and [other.dat](../spec_tests/conformance/standalone/spec_example_assets/other.dat) in a directory named `spec_example_assets` next to the source file. The first file contains `hello` with no trailing newline. The program prints `hello` and the byte count `5`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_embed_example.nv -->

```nova
module standalone.spec_embed_example

fn main() Io -> () {
    ro text = embed_str("spec_example_assets/hello.txt")
    ro bytes = embed("spec_example_assets/hello.txt")
    println(text)
    println(bytes.len())
}
```

The program prints these lines.

```text
hello
5
```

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

The pattern `*.txt` selects only `hello.txt`. The output is `1`, `true`, `false`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_glob_example.nv -->

```nova
module standalone.spec_glob_example

fn main() Io -> () {
    ro files = embed_dir("spec_example_assets", glob: "*.txt")
    println(files.len())
    println(files.has("hello.txt"))
    println(files.has("other.dat"))
}
```

The program prints these lines.

```text
1
true
false
```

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

Merge two disjoint sets. The result contains `2` entries. The first path is `hello.txt`, and the lookup for `other.dat` succeeds.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_merge_example.nv -->

```nova
module standalone.spec_merge_example

fn main() Io -> () {
    ro texts = embed_dir("spec_example_assets", glob: "*.txt")
    ro data = embed_dir("spec_example_assets", glob: "*.dat")
    ro files = texts.merge(data)
    println(files.len())
    println(files.paths()[0])
    println(files.get("other.dat").is_some())
}
```

The program prints these lines.

```text
2
hello.txt
true
```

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

## Items bodies

Under [D511](decisions/03-syntax.md#current-d511), the block body of a
function, a method or a full closure is an **items body** when its declared
result type is marked `#from_items`. Each expression statement of the block
becomes an item of the result. An expression body after `=>` still yields
its value directly.

A typed local initializer has an items body too, as in `ro elem View = { … }`
and `mut elem View = { … }`. A brace group with the shape of a record
literal, such as `{ label: "rec", kids: [] }` or `{ label }`, remains a
record literal.

A parameter typed as a function that returns a marked type is a slot. A
trailing block after the call under D43 is the items body of that closure,
as in `Column() { Text("a") }`.

[D527](decisions/03-syntax.md#current-d527) allows `ForEach(tasks) { |task| Card(task) }` as a final positional argument. The parenthesized argument list must be nonempty and entirely positional. In `make() { |x| x }` a parameterless block still returns a closure. A signature mismatch in the new form reports `E_TRAILING_CLOSURE_SIGNATURE`. To return a function from the block after a nonempty argument list, parenthesize it as in `make(2) { (|x| x + 1) }`.

D527 covers method calls such as `obj.run(2) { |x| x + 1 }` and selection of a unique overload. Tests separately reject a closure with the wrong arity for a method and a closure with an incompatible result in an overloaded call.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_from_items_example.nv -->

```nova
module standalone.spec_from_items_example

#from_items
type View {
    label str
    kids []View
}

fn View.new(cap int = 0) -> View => { label: "", kids: Vec[View].new(cap: cap) }

fn View mut @push(elem View) -> @ { @kids.push(elem) }

fn Text(s str) -> View => { label: s, kids: [] }

fn App(n int) -> View {
    Text("a")
    if n > 1 { Text("c") }
    Text("last")
}

fn main() Io -> () {
    ro page View = App(2)
    for kid in page.kids { println(kid.label) }
}
```

```text
a
c
last
```

- The compiler creates the builder before the first statement and passes
  the number of item positions as `cap`. `cap` is a capacity hint, not an
  obligation.
- An item is an expression statement of a type other than `()`. Its type
  is the parameter type of `push`; any other type is rejected. Statements
  of type `()` run as usual.
- The arms of `if`, `else if` and `match` and the bodies of `for`, `while`
  and `loop` are items regions that share the builder. An `if` with `else`
  is a value, not an item: bind it first and record the binding.
- `return` is rejected inside an items body. To pick one value, use `if`
  and `else` or a binding. To leave early, use an expression body.
- `?` keeps its rule for `Result` and `Option`, where the attribute does
  not apply. `!!` is valid in an item.
- The blocks `consume X = e { … }`, `with E = … { … }` and `unsafe { … }`
  stay ordinary and cannot add items.
- The block bodies of `new`, `push` and `finish` on the marked type and on
  its builder stay ordinary under D40: they define how the value is built.
- An empty body is legal, and a body with one item goes through the builder.
  The value of the body is the builder, or `b.finish()` for `#from_items(B)`,
  exactly once on every normal exit.

### Builders on protocol method requirements

Under [D516](decisions/03-syntax.md#current-d516), place
`#from_items(TreeBuilder)` immediately before a method requirement such
as `@body() -> gen[Renderable]` inside a protocol. The builder is required
here. The protocol declaration itself cannot carry the attribute.

The implementing block inherits the builder. For a separately declared
method, `#impl(P)` on the type or method establishes the link (D186, D268).
Default bodies and implementations in protocol literals already have it.
Structural compatibility alone leaves an existing body unchanged.
Different builders inherited by the same method conflict. Inheriting
the same builder twice still produces a single collection.

The builder name resolves at the requirement. Its D511 contract is
checked there, with dependent checks made after substitution. Each normal
exit yields `b.finish()` exactly once, even for an empty block or when the
builder and result types coincide. The concrete result must match the
declared result. For `-> gen[Renderable]`, it supplies the single hidden
concrete type for this specialization under D515 and must satisfy
`Renderable`. The bound alone does not trigger collection.

This rule applies only to the implementing block. It takes precedence
over collection on the result record. The bodies of the contract members
`new`, `push` and `finish` stay ordinary. An expression body after `=>`
yields its value directly. A nested trailing block under D43 uses its
own slot result type.

<!-- nova-example: ../spec_tests/conformance/standalone/d516_embedded.nv -->

```nova
module standalone.d516_embedded

type Counter { n int }
fn Counter.new(cap int = 0) -> Self => { n: cap }
fn Counter mut @push(x int) -> () { @n += x }
// nova:allow W_CONSUME_NAKED_NAME -- D511 and D516 call the builder method by its required name finish
fn Counter consume @finish() -> int => @n + 10

type BaseCount protocol {
    #from_items(Counter)
    @total() -> int
}
type ExtendedCount protocol {
    use BaseCount
}

#impl(ExtendedCount)
type Part { id int }
fn Part @total() -> int { @id; 3 }

fn through_protocol(p ExtendedCount) -> int => p.total()
fn main() Io -> () {
    ro p = Part { id: 3 }
    println(p.total())
    println(through_protocol(p))
}
```

```text
18
18
```

### Builder contract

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

## Naming conventions

Use `OrderLine` for a type and `line_total`, `first_line` and `unit_price` for a function, local name and field. One item costs `7`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_names_example.nv -->

```nova
module standalone.spec_names_example

type OrderLine { unit_price int }

fn line_total(line OrderLine, count int) -> int => line.unit_price * count

fn main() Io -> () {
    ro first_line = OrderLine { unit_price: 7 }
    println(line_total(first_line, 1))
}
```

The program prints one line.

```text
7
```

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
to top-level declarations (D125).

> **Nova Oracle limitation.** A local name such as `int` may trigger no warning.

A declared type name must have at least two characters
(`E_TYPE_NAME_TOO_SHORT`). A type parameter name must be a single
uppercase Latin letter. Declaring `[Item]` is an error even if no type
named `Item` is visible. For `[__T]`, `E_RESERVED_NAME` takes precedence
under D487.

The word `gen` (short for *generic*) has a special meaning in
[signatures](protocols.md#type-parameters-and-bounds). Declaring a
parameterized type or alias named `gen` is an error. The diagnostic
suggests renaming it to `Gen`. Other uses of the name, including a
variable `gen` and the expression `gen[i]`, remain valid. A bare
receiver is written `gen[T]`, as in `fn gen[T] @to_str() -> str`
([D422](decisions/02-types.md#current-d422)).
Declare each parameter at its first occurrence in the receiver type.
Write `gen[T]`, `[]gen[T]` or `(gen[T], T)`. Using a `fn[T]` prefix before
these receivers produces `E_RETRACTED_RECEIVER_PREFIX`.
[D514](decisions/02-types.md#current-d514)

> **Nova Oracle limitation.** The compiler may accept a type parameter
> name with several letters. Use `[T]` and update references to that parameter.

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

[D519](decisions/03-syntax.md#current-d519) defines membership.
[D524](decisions/03-syntax.md#current-d524) revises how a named argument of
an attribute is written: `name: value`, as in a named argument of a call —
`#ui(order: 1)`, `#stable(since: "1.0")`, `#serde(rename: "x")`. The rule is
one for a declared attribute and for a compiler directive with named
arguments (the documentation attributes of [D105](decisions/09-tooling.md#current-d105) among them). Flags stay (`#ui(hidden)`), positional arguments stay
(`#since("1.0")`), and `=` keeps its meaning outside an attribute's
parentheses (a field default `x int = 1`, an assignment). The former spelling
`name = value` is refused with `E_ATTR_ARGUMENT_EQUALS`. `#cfg(...)` is a
predicate and is not touched. The examples of D520 below carry their arguments
as D524 writes them.

[D520](decisions/03-syntax.md#current-d520) lets a library declare an
attribute. An attribute is an ordinary record marked with `#attr` and its
targets, `field`, `fn` or `variant` (D532):

<!-- nova-example: ../spec_tests/conformance/d520_support/ui.nv -->

```nova
module d520_support.ui

#attr(field)
export type Ui {
    label str = ""
    hidden bool = false
    order int = 0
}

test "Ui uses the declared defaults" {
    ro ui = Ui {}
    assert(ui.label == "")
    assert(!ui.hidden)
    assert(ui.order == 0)
}
```

Apply it by the snake_case name of the type, in the module that declares it or
through an explicit import. The name follows the import, so `Ui as PanelUi`
gives `#panel_ui`.

<!-- nova-example: ../spec_tests/conformance/standalone/d520_field_example.nv -->

```nova
module standalone.d520_field_example

import spec_tests.conformance.d520_support.ui.{Ui}

type Task {
    #ui(label: "task.title", order: 1)
    #ui(hidden: false)
    title str
    #ui
    internal str
}

fn main() Io -> () {
    println("built")
}
```

The program prints this line.

```text
built
```

Applications of one attribute on one field merge into one value. A flag means
`name = true`. A bare `#ui` marks presence and brings no parameter, so it may
stand next to an application with arguments. Repeating a parameter is an error.
Parameters are merged before the check for a required one.

<!-- nova-example: ../spec_tests/conformance/standalone/d520_merge_example.nv -->

```nova
module standalone.d520_merge_example

import spec_tests.conformance.d520_support.ui.{Ui}

type Task {
    #ui
    #ui(order: 2)
    title str
}

fn main() Io -> () {
    println("built")
}
```

The program prints this line.

```text
built
```

An attribute is also used in its own module, without an import.

<!-- nova-example: ../spec_tests/conformance/standalone/d520_own_module_example.nv -->

```nova
module standalone.d520_own_module_example

#attr(field)
type Mark {
    note str = ""
}

type Task {
    #mark(note: "later")
    title str
}

fn main() Io -> () {
    println("built")
}
```

The program prints this line.

```text
built
```

Arguments are constant expressions without effects. A default that an
application really takes is judged there, the defaults it builds included; an
explicit value suppresses its default. `#attr(fn, repeatable)` declares an
attribute whose applications stay separate and keep their source order.

<!-- nova-example: ../spec_tests/conformance/standalone/d520_fn_example.nv -->

```nova
module standalone.d520_fn_example

import spec_tests.conformance.d520_support.route.{Route}

#route(method: "GET", path: "/tasks")
#route(method: "GET", path: "/items")
fn tasks() -> int {
    1
}

fn main() Io -> () {
    println("built")
}
```

The program prints this line.

```text
built
```

Read attributes from a field descriptor, as task NovaUI 004 defines it.
`Ui in field.attrs` is true only for an explicit application. `field.attrs[Ui]`
is `Option[Ui]`: the merged value, or `None` when the attribute was not
applied, and then no default is evaluated. `field.ui` is the value itself: the
merged one, or, when the attribute was not applied, the defaults of all fields
computed where it is read; a field without a default makes the short form
`E_ATTR_READ_UNDEFINED`. `F.attrs.all[Route]()` lists the records in source
order and is empty when the attribute was not applied; `F.route` and
`F.attrs[Route]` are always `E_ATTR_REQUIRES_ALL`. Compiler directives such as `#serde` and
`#cfg` ([D96](decisions/09-tooling.md#current-d96)) keep their own rules. An
unknown name is `E_ATTR_UNKNOWN`. A call is not changed by an attribute:
`Config {}` is the record, `Config() {}` is the function.

<!-- nova-example: ../spec_tests/conformance/standalone/d520_explicit_parens_example.nv -->

```nova
module standalone.d520_explicit_parens_example

type Text { label str }
type Config { v int = 1 }
fn Config(body fn() -> Text) -> Text { body() }

fn main() Io -> () {
    ro a = Config {}
    println("record ${a.v}")
    ro b = Config() { Text { label: "a" } }
    println("call ${b.label}")
}
```

The program prints these lines.

```text
record 1
call a
```

In `key in collection`, evaluate the key first, then the collection,
each once. Call the collection's ordinary `@contains` method with that key.
The method must return `bool`. The single spelling `!in` negates that
result. Both operators have the precedence of `<`. Use parentheses
when combining membership with another comparison. Short-circuiting
skips both operands and the call. For example, `"tit" in "title"`
and `"x" !in "title"` both yield true.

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
- `Display`/`@display(mut f Fmt)` — string representation for
  `${expr}` interpolation. Use `#impl(Display)` for a derived implementation
  ([D422](decisions/02-types.md#current-d422), [D186](decisions/02-types.md#current-d186)).
- `@hash()` — hash, `@clone()` — copy, `@iter()`/`@next()` — iterator.
- **Error names** ([D30](decisions/03-syntax.md#current-d30)) — with a type / domain:
  `ParseComplexError`, `ParseIntError`, `DbError`, `OverflowError`.
  Do not use generic `ParseError`, `ValueError`, `Exception` —
  import collisions, ambiguity for AI.

- Use `@is_X()` for a boolean predicate. Use `is` for a type test
  ([D54](decisions/03-syntax.md#current-d54)). Both `shape is Circle` and `shape is Shape.Circle` test a variant.
  The qualifier must name the value's sum type. For `arg any`, use
  `arg is int`. Extract the variant value with `if X(n) = v` (D34).
- Use `as` for an explicit cast (D54) and `X.from` for a conversion
  through a constructor.
- Field privacy — the `priv` modifier; the `_`-prefix for "privacy by
  contract" is not used in Nova (details —
  [Visibility and module declarations](#visibility-and-module-declarations) below).
- Test names — natural-language strings: `test "insert and get"`,
  not `"test_insert_and_get"`.

See [Ownership and borrowing](ownership.md#copying-and-transferring-ownership)
for rules on copying and consuming values and [Type system](types.md#named-tuples)
for tuples with named fields.

### Built-in names and types

No import is needed for `Option` or `Result`. Both checks print `true`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_prelude_example.nv -->

```nova
module standalone.spec_prelude_example

fn main() Io -> () {
    ro item Option[int] = Some(7)
    ro result Result[int, str] = Ok(7)
    println(item.is_some())
    println(result.is_ok())
}
```

The program prints these lines.

```text
true
true
```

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

### Static field iteration

**Draft.** [D525](decisions/02-types.md#current-d525) describes field traversal in
a record declaration. D531 covers traversal inside a function.

Inside a record declaration, `for field in T` iterates at compile time. Each source field emits at most one member with the same name, and a projected member never shares its name with another member of the composition: both are `E_FIELD_PROJECTION_MULTIPLE`. The binder is local to the loop. A pure static boolean condition can exclude a field. This is the first context for reading field attributes under [D520](decisions/03-syntax.md#current-d520).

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

[D531](decisions/02-types.md#current-d531)

Use `for f in Task.fields` to enumerate metadata without an instance. If `task` has type `Task`, `for f in task.type.fields` enumerates the same accessible fields in declaration order. Only a variable or parameter name may precede `.type`. Bind a call first, for example `ro task = load()`. The call runs once even if the traversal is empty.

<!-- nova-example: ../spec_tests/conformance/standalone/d531_syntax_example.nv -->

```nova
module standalone.d531_syntax_example

type Controls { title str, status str }

fn AutoField(text str) Io -> () { println(text) }

fn main() Io -> () {
    ro controls = Controls { title: "Title", status: "Status" }
    for f in controls.type.fields {
        AutoField(controls[f])
    }
}
```

The program prints the following lines.

```text
Title
Status
```

A descriptor belongs to a concrete type. The same `f` can read `before[f]` and `after[f]` on two instances of that type. A different owner is rejected during checking. The declaring module of the function determines visibility. Nested descriptors are independent. Reads preserve the exact field type. Writes through descriptors are forbidden. Ordinary indexing and `for f in T` in record declarations are unchanged.

The field descriptor `f` is local to the loop body. You cannot store it,
return it, pass it as an ordinary value or capture it in a closure.
Even with no accessible fields, the compiler checks syntax and names
independent of `f`. It checks types, overload resolution and ownership
separately for each accessible field. The function contract includes the
effects of every applicable step.

### Static variant traversal

[D532](decisions/02-types.md#current-d532) extends D52 and D520.

Traverse visible declarations in source order regardless of numeric tags. Imports and specializations preserve ownership and access. The descriptor `v` is scoped to the loop body. Read its name via `v.name`, attributes via `v.attrs`, and nested payload fields via `v.fields`. Only a unit variant supplies `v.value` of the enclosing sum type. Payload traversal describes the schema without constructing an instance. D531 record traversal is unchanged.

`Status.variants.require_unique { |v| v.menu.wire }` checks the keys of all accessible variants at compile time before UI filtering. Tuple keys compare component by component. A duplicate identifies both declarations.

<!-- nova-example: ../spec_tests/conformance/standalone/d532_syntax_example.nv -->

```nova
module standalone.d532_syntax_example

#attr(variant)
type Caption { label str }

type Status enum
    | #caption(label: "Waiting") Planned
    | #caption(label: "Working") Active

fn main() Io -> () {
    for v in Status.variants { println(v.caption.label) }
}
```

The program prints the following lines.

```text
Waiting
Working
```

### Named functions in a static pack

A [static pack](functions.md#static-packs-d529-d530) can retain the declaration
of a named function passed directly, through a type alias or by static forwarding.
At each step, `f.name` gives its name and `f.attrs` gives its attributes (D520).
Use `f.attrs.required[T]` when exactly one explicit attribute of type `T` is required.

For an aliased import, `f.name` gives the original function name.
Closures, opaque wrappers, factory results and functions selected at
runtime do not expose this metadata. Conversion to an ordinary function
value also loses the link to the declaration.

Both functions carry a `RouteTag` attribute. For each function, `describe`
prints its name and the path from the attribute in argument order.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_function_pack_example.nv -->

```nova
module standalone.spec_function_pack_example

#attr(fn)
type RouteTag { ro path str }

#route_tag(path: "/users")
fn users() -> int => 42

#route_tag(path: "/admins")
fn admins() -> int => 61

fn describe(funcs ...fn() -> int) Io {
    for f in funcs {
        println(f.name)
        println(f.attrs.required[RouteTag].path)
    }
}

fn main() Io {
    describe(users, admins)
}
```

```text
users
/users
admins
/admins
```

[D528](decisions/03-syntax.md#current-d528)

## Visibility and module declarations

Another module can call `answer`. Its helper `twice` stays inside this module.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_visibility_example.nv -->

```nova
module standalone.spec_visibility_example

fn twice(n int) -> int => n * 2

export fn answer() -> int => twice(21)

fn main() Io -> () { println(answer()) }
```

The program prints one line.

```text
42
```

See [Modules](modules.md) for declaration visibility, `priv` scopes,
and initialization of module values.

See [D184](decisions/03-syntax.md#current-d184) for declaration and binding modes.

Under D518, module-level `mut` requires an initializer and main-thread or thread-local storage.

Function placement admits `#thread(pool)` and `#thread(new)`. Use `MainThread` or `SameThread` to constrain the caller.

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

The `///` comment documents the exported function `square`. Calling it with 3 gives `9`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_documentation_example.nv -->

```nova
module standalone.spec_documentation_example

/// Return the square of the input.
export fn square(n int) -> int => n * n

fn main() Io -> () { println(square(3)) }
```

The program prints one line.

```text
9
```

Write an attribute as `#name` or `#name(…)` without square brackets
(D96). For example, `#since("1.2")` records when an item appeared.
`#hide_doc` omits it from generated documentation without changing
visibility. On a re-export, `#doc(inline)` includes the target's
documentation and `#doc(no_inline)` links to it (D105).

Doc-comment lines `///` may stand before, between and after the attributes
of one declaration, and a blank line inside that prefix does not detach
them (D96, amendment of 2026-12-24). The texts of the blocks are joined in
the order of the source; a blank line of the source adds no line to the
documentation. `#doc(summary: "...")` replaces the automatically extracted
first sentence wherever it stands among the doc lines; a second one is
`E_DOC_ATTR_REPEATED`, and one without a doc comment is
`E_DOC_ATTR_WITHOUT_DOC` (D105).

```text
/// Before.
#deprecated
/// Middle.
#stable(since: "1.0")

/// After.
export type Card { n int }
```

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

### Conditional declarations

Exactly one definition of `platform` is active. Both return a nonempty string, so the program prints `true` on either target.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_conditional_example.nv -->

```nova
module standalone.spec_conditional_example

#cfg(os.linux)
fn platform() -> str => "linux"

#cfg(!os.linux)
fn platform() -> str => "other"

fn main() Io -> () { println(!platform().is_empty()) }
```

The program prints one line.

```text
true
```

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

Placing `#cfg(os.linux)` and `#cfg(feature.tls)` before the same
function is equivalent to writing `#cfg(os.linux && feature.tls)`.

The compiler checks declaration syntax even for an inactive function,
but skips semantic checks of its body. Inactive functions do not
participate in name conflicts, shadowing or overload resolution.
A matching condition gives no preference between active candidates.
See [Modules](modules.md) and [D495](decisions/07-modules.md#current-d495).

## Concurrency

The child prints `child`. The `supervised` scope waits for it to finish before the parent prints `joined`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_spawn_example.nv -->

```nova
module standalone.spec_spawn_example

fn main() Io -> () {
    supervised {
        spawn { println("child") }
    }
    println("joined")
}
```

The program prints these lines.

```text
child
joined
```

In `supervised { … }`, start a child fiber with the statement
`spawn { … }`. The entry point `main` has an implicit scope. A `spawn`
statement has type `()` and cannot bind a handle for joining the child.
The scope evaluates the final expression of its body before joining
its children. On success it returns the value already computed. To read
a result after a child has finished, start the child in a nested scope
and read the result after that scope exits.

Use `detach { … }` to start a fiber that the scope does not join. This
requires the static `Detach` permission. A test root grants it, while
`forbid Detach` prohibits the launch. If a handler operation can launch
an orphan directly or through a call, the permission is checked where the
operation is invoked. Its thread and exclusivity requirements are checked
at that site too. In
`parallel for x in xs { … }`, a body of type `T` other than `()` yields
a slice `[]T` in completion order. A body of type `()` yields `()`.
Capture restrictions apply to all three forms of launch.
[D50](decisions/06-concurrency.md#current-d50) · [D92](decisions/06-concurrency.md#current-d92) ·
[D71](decisions/06-concurrency.md#current-d71) → [D414](decisions/06-concurrency.md#current-d414)

The range `1..4` yields 1, 2 and 3. The squares can arrive in any order. Their count and sum are always `3` and `14`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_parallel_example.nv -->

```nova
module standalone.spec_parallel_example

fn main() Io -> () {
    ro squares = parallel for n in 1..4 { n * n }
    println(squares.len())
    mut sum = 0
    for square in squares { sum += square }
    println(sum)
}
```

The program prints these lines.

```text
3
14
```

Use `spawn consume a, b { … }` or `detach consume a, b { … }` to transfer
bindings at launch. The list is checked and transferred as a unit.
In `spawn consume x = expr { … }`, the child binds the result to `x`.
An independent value gives the child a snapshot. A tracked resource
changes owners. The form `a, b = expr` is invalid. The same rules apply
to `detach`.
[D415](decisions/06-concurrency.md#current-d415) → [D503](decisions/06-concurrency.md#current-d503)

The child gets a binding called `result` at launch and prints `42`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_transfer_example.nv -->

```nova
module standalone.spec_transfer_example

fn main() Io -> () {
    ro input = 21
    supervised {
        spawn consume result = input * 2 { println(result) }
    }
}
```

The program prints one line.

```text
42
```

Use a single channel family in `select { … }`. A
`Some(value) = rx => { … }` arm receives a value, `None = rx => { … }`
matches a closed and empty channel, and `_ = rx => { … }` accepts either
result. A `tx.send(value) => { … }` arm sends a value. Place a guard
before the arrow, as in `Some(v) = rx if ready => { … }`. A false guard
disables its arm. If no operation is ready, a default arm `_ => { … }`
runs without waiting.

The detached fiber sends `7`. Here `select` waits for a channel operation, so the parent prints `7` before exiting.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_detached_example.nv -->

```nova
module standalone.spec_detached_example

fn main() Io Detach -> () {
    ro (tx, rx) = Channel[int].new(1)
    detach {
        if !tx.send(7) { panic("channel closed") }
    }
    select {
        Some(value) = rx => { println(value) }
        None = rx => { println("closed") }
    }
}
```

The program prints one line.

```text
7
```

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

## Test blocks

Run the example with `nova test`. The test installs a handler that returns `7` and checks the value with `assert`.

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

A top-level `bench "name" { … }` contains exactly one `measure { … }`
block (D121). Statements before and after it run once, outside the
measurement. Only `nova bench` samples the measured block. Both names
are contextual. A string after `bench` starts the declaration, and
`measure` introduces a measurement block inside it.

Here `nova test` checks the result of `twice(21)`. Run `nova bench` to measure the call with the same input.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_benchmark_example.nv -->

```nova
module standalone.spec_benchmark_example

fn twice(n int) -> int => n * 2

bench "double an integer" {
    ro input = 21
    measure { bench.opaque(twice(input)) }
}

test "double the input" {
    assert(twice(21) == 42)
}
```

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

`// EXPECT_TIMEOUT_MS 5000` gives the test program five
seconds to run. Each compiler and linker invocation keeps its own
`--timeout` budget. Use `EXPECT_TIMEOUT` to expect a timeout (D304).

## Panic

Run this example with `nova test`. The test passes because the panic message contains `empty name`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_panic_example.nv -->

```nova
module standalone.spec_panic_example

test "reject an empty name" panics "empty name" {
    ro name = ""
    if name.is_empty() { panic("empty name") }
}
```

The first assertion succeeds. The second test expects a panic, so the failed assertion also produces a passing test.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_assert_example.nv -->

```nova
module standalone.spec_assert_example

test "a positive value passes" {
    assert(7 > 0)
}

test "a failed assertion panics" panics "" {
    assert(false)
}
```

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
expression. The `Err` value may have been created earlier.

> **Nova Oracle limitation.** A text report can label `!!` as `(?)`.

The `kind` field distinguishes `fail`, `typed`, `panic` and `cancel`.
For a typed failure, `payload_type` identifies the payload type.
The `suppressed` field lists suppressed cleanup failures. The format controls output only. Access from a handler through `report()` is
specified separately. [Report fields and programmatic access](effects.md#failure-reports).
[D462](decisions/08-runtime.md#current-d462) · [D463](decisions/08-runtime.md#current-d463)

> **Nova Oracle limitation.** Access to the report from code is limited.

## Topics moved to other chapters

- <a id="type-annotations"></a>[Type annotations](types.md#type-annotations)
- <a id="type-declarations"></a>[Type declarations](types.md#type-declarations)
  - <a id="temporary-consume-values-in-borrowing-positions"></a>[Temporary `consume` values in borrowing positions](types.md#temporary-consume-values-in-borrowing-positions)
  - <a id="recursive-types-and-indirect"></a>[Recursive types and `indirect`](types.md#recursive-types-and-indirect)
  - <a id="serialization-attributes"></a>[Serialization attributes](types.md#serialization-attributes)
  - <a id="structural-reflection"></a>[Structural reflection](types.md#structural-reflection)
- <a id="constructing-values"></a>[Constructing values](types.md#constructing-values)
  - <a id="dynamic-and-fixed-length-arrays"></a>[Dynamic and fixed-length arrays](types.md#dynamic-and-fixed-length-arrays)
- <a id="collection-literals"></a>[Collection literals](types.md#collection-literals)
- <a id="extending-a-vector"></a>[Extending a vector](types.md#extending-a-vector)
- <a id="numeric-methods-in-the-standard-library"></a>[Numeric methods in the standard library](types.md#numeric-methods-in-the-standard-library)
- <a id="type-conversions"></a>[Type conversions](types.md#type-conversions)
- <a id="function-bodies-and-results"></a>[Function bodies and results](functions.md#function-bodies-and-results)
  - <a id="returning-the-receiver"></a>[Returning the receiver](functions.md#returning-the-receiver)
- <a id="closures"></a>[Closures](functions.md#closures)
- <a id="function-arguments-after-call-parentheses"></a>[Function arguments after call parentheses](functions.md#function-arguments-after-call-parentheses)
- <a id="named-arguments-and-default-parameter-values"></a>[Named arguments and default parameter values](functions.md#named-arguments-and-default-parameter-values)
  - <a id="variadic-parameters"></a>[Variadic parameters](functions.md#variadic-parameters)
  - <a id="compile-time-function-evaluation"></a>[Compile-time function evaluation](functions.md#compile-time-function-evaluation)
- <a id="methods-and-static-functions"></a>[Methods and static functions](functions.md#methods-and-static-functions)
  - <a id="visibility-and-lookup"></a>[Visibility and lookup](functions.md#visibility-and-lookup)
  - <a id="argument-evaluation-order"></a>[Argument evaluation order](functions.md#argument-evaluation-order)
  - <a id="method-values"></a>[Method values](functions.md#method-values)
  - <a id="type-parameters-on-methods"></a>[Type parameters on methods](functions.md#type-parameters-on-methods)
- <a id="delegation-with-use-name-type"></a>[Delegation with `use name Type`](functions.md#delegation-with-use-name-type)
- <a id="operator-overloading"></a>[Operator overloading](functions.md#operator-overloading)
  - <a id="slice-indexing"></a>[Slice indexing](functions.md#slice-indexing)
  - <a id="string-indexing-and-comparison"></a>[String indexing and comparison](functions.md#string-indexing-and-comparison)
- <a id="effects-in-the-signature"></a>[Effects in the signature](functions.md#effects-in-the-signature)
- <a id="effect-handlers"></a>[Effect handlers](functions.md#effect-handlers)
- <a id="restricting-effects"></a>[Restricting effects](functions.md#restricting-effects)
- <a id="parameter-passing"></a>[Parameter passing](ownership.md#parameter-passing)
  - <a id="access-through-a-raw-pointer"></a>[Access through a raw pointer](ownership.md#access-through-a-raw-pointer)
  - <a id="pointer-distance-and-range-copying"></a>[Pointer distance and range copying](ownership.md#pointer-distance-and-range-copying)
  - <a id="ownership-through-pointers"></a>[Ownership through pointers](ownership.md#ownership-through-pointers)
  - <a id="reference-types"></a>[Reference types](ownership.md#reference-types)
  - <a id="field-mutability"></a>[Field mutability](ownership.md#field-mutability)
- <a id="value-placement-and-passing"></a>[Value placement and passing](ownership.md#value-placement-and-passing)
- <a id="protocols"></a>[Protocols](protocols.md#protocols)
  - <a id="method-lookup-and-signature-checks"></a>[Method lookup and signature checks](protocols.md#method-lookup-and-signature-checks)
  - <a id="protocols-in-function-types"></a>[Protocols in function types](protocols.md#protocols-in-function-types)
- <a id="type-parameters-and-bounds"></a>[Type parameters and bounds](protocols.md#type-parameters-and-bounds)
  - <a id="type-sets"></a>[Type sets](protocols.md#type-sets)
- <a id="contracts"></a>[Contracts](contracts.md#preconditions-and-postconditions)
  - <a id="verification"></a>[Verification](contracts.md#verification)
