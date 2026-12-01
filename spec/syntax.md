---
source_rev: ad7336d39
source_date: 2026-08-04
---

> **Informative translation; the Russian text is normative.**
>
> Russian original (normative): [syntax.md](syntax.md)

# Nova — syntax

<!-- Editing rule: this document describes the language IN THE PRESENT
     TENSE — "as is". The history of changes (what was retracted,
     when and why) lives in spec/decisions/ (D-blocks with retraction
     banners) — do not move it here. Allowed exceptions:
     (a) honesty markers "not yet implemented" with a plan link;
     (b) a short "Nova has no X — use Y" for constructs familiar from other
     languages, without dates or retraction numbers. -->

## Minimal examples

```nova
// Hello world — никаких main, package, import для stdlib
print("hello")

// Чистая функция: нет эффектов, нет ошибок, детерминирована
fn double(x int) -> int => x * 2
```

## Tagged template literals — `tag\`...\``

A literal with a tag prefix is processed by the `tag` function. Returns
the type chosen by the function (not necessarily `str`):

```nova
ro j = json`{"name": "alice"}`              // -> Json
ro q = sql`SELECT * FROM users WHERE id = ${user_id}`   // -> Sql, безопасно
ro r = regex`\d+\.\d+`                       // -> Regex, raw
```

A byte blob is a separate `x"…"` literal (hex digits → `[]u8`), not a
tagged template: `ro b = x"deadbeef"` (D412, implemented —
[Plan 186](../docs/plans/186-hex-blob-embed.md), implemented 2026-07-09).

**Interpolation via `${expr}`** — the tag function receives the parts and
arguments **separately**, which provides safety (protection from SQL
injection):

```nova
sql`SELECT * FROM users WHERE name = ${name}`
// → sql(["SELECT * FROM users WHERE name = ", ""], [name])
// функция передаёт name как параметр, не склеивает в строку
```

**Multiline** works naturally. Escapes: `` \` ``, `\\`, `\${` — literal.
The rest of the characters — raw (convenient for regex and SQL).

**Standard tags (stdlib MVP plan):** `json`, `sql`, `regex`.

**Your own tag** — an ordinary function:

```nova
export fn url(parts []str, args []str) -> Url => ...

ro u = url`https://api.example.com/users/${user_id}`
```

**Escapes inside a backtick body — exactly three:** `` \` ``, `\\`, `\$`.
Anything else after `\` passes through as TWO characters, which is what makes
`` regex`\d{3}-\d{4}` `` work without doubling. A backtick literal needs no tag:
a bare one interpolates just like `"..."`.

Details — [D48](decisions/03-syntax.md#d48), amended by
[D467](decisions/03-syntax.md#d467) §5–§7 (2026-08-30): the escape set is closed
to three (`\n`/`\t` removed — the form is multi-line, so a newline is typed, and
expanding them broke paths and regexes), a bare backtick became a legal form, and
the body's indentation and CRLF are normalised.

## String interpolation — `"... ${expr} ..."`

In an ordinary string literal `"..."` (without a tag prefix) expression
interpolation via `${expr}` is allowed. This is **sugar** over concatenation
with `str.from(...)`:

```nova
ro name = "alice"
ro age  = 30
ro s = "Hello, ${name}, you are ${age}"
// = "Hello, " + str.from(name) + ", you are " + str.from(age)
```

Each `${expr}` is printed by the `Display` protocol — primitives and
prelude types implement it themselves; a user type hooks in with
`@display(mut f Fmt)` ([D422](decisions/02-types.md#d422)), and a bare
`${x}` additionally needs the explicit opt-in `#impl(Display)`
([D186](decisions/02-types.md#d186)). A literal `${` in a string — via
escape: `"\${name}"`.

What exactly gets printed for a structural type with no `@display` of its own
but with the `#impl(Display)` gate in place: the compact form WITHOUT field
names -- `Point(1, 2)`, and for a sum `Some(5)`, payload as a value. The named
form `Point { x: 1, y: 2 }` belongs to `${x:?}` and the `Debug` protocol, not to
`Display` ([D422](decisions/02-types.md#d422) §4, and the D109 amendment of
2026-09-18). For primitives the two coincide (`42`, `true`) -- the difference
exists only for structural types.

The protocol list in `#impl` is NON-EMPTY: several protocols go in ONE
annotation separated by `+` (`#impl(Display + Equal)`), while `#impl()` and a
bare `#impl` are an error (`E_IMPL_NO_PROTOCOLS`) — the annotation exists to say
the author opted IN, and opting into nothing opens no gate
([D186](decisions/02-types.md#d186), amendment 2026-09-18).

> **Corrected 2026-09-18; three retracted claims stood here at once,** and this
> is the only place on the page that says why — the same correction is applied
> below without repeating the reason. It read: "rendered via `str.from(v)` …
> `@display(mut w Write)`, [D73]". (1) There is no built-in `str.from(v)` for a
> primitive — amendment D54 (`03-syntax.md`); only a USER overload
> `fn str.from(T)` is live. (2) The signature was replaced by D422 (2026-07-15,
> keystone). (3) D73 was retracted IN FULL on 2026-07-06 (`08-runtime.md`)
> together with `From`/`Into`.
>
> **How it was found, and why that matters:** `paradigm.ru.md` has been writing
> `@display(mut f Fmt)` all along, so the two overview pages contradicted EACH
> OTHER. Two overviews disagreeing proves more than a pointer to a D-block. An
> overview ranks below a D-block but ABOVE the compiler — so anyone who wrote
> the method from this page got a refusal and was right by the page. The
> retracted text is left visible: it still stands in the older D-blocks, and a
> reader arriving from there would otherwise conclude the mistake was theirs.

**The escape set inside `"..."` is CLOSED** ([D467](decisions/03-syntax.md#d467)
§2, 2026-08-29): `\n \t \r \\ \" \0 \$ \xNN \u{H…}` plus `\` before a line break,
which continues the line and eats the next line's leading spaces (§3). Anything
else after `\` is an error, not a pass-through — an open set would mean that
adding a form tomorrow changes the meaning of text written today.

`\xNN` is a CODE POINT U+00NN, not a raw byte (amended 2026-08-30): `str` is
UTF-8 only, so a byte reading would let one escape build an invalid string. For
raw bytes the door is `Buffer`/`[]byte`.

Details — [D44 — string literals and interpolation](decisions/03-syntax.md#d44),
amended by [D467](decisions/03-syntax.md#d467).

## Separators: newline, `;` and `,`

The separator follows the **nature of the construct**, not its place
([D452](decisions/03-syntax.md#d452)):

| what is separated | meaning | multi-line | on one line |
|---|---|---|---|
| statements | a sequence, "then" | newline | `;` |
| `match` arms | alternatives, "or" | newline | `,` |
| record fields, arguments, imports, elements | a list, "and also" | `,` | `,` |

A **newline** separates statements. **`;` is required** for several statements
on one line — and only there:

```nova
ro x = 1                        // newline separates
ro y = 2
foo(x, y)

ro a = 1; ro b = 2; foo(a, b)  // ; for a single line
```

Multi-line `match` arms are separated by a newline **only**; single-line arms by
a comma. `;` between arms is rejected (it promises a sequence where the arms are
mutually exclusive — exactly one runs), and so is a comma in the multi-line form
(the newline has already separated them):

```nova
match code {                    // multi-line — no commas
    200 => "ok"
    404 => "not found"
}

ro s = match code { 200 => "ok", 404 => "not found" }   // one line — comma
```

In argument lists, record fields, imports and array elements the comma is
required in **both** forms: inside brackets a newline is a legal continuation of
the expression (see below), so without a comma an element boundary is
indistinguishable from a wrapped long line.

A newline is **ignored** in positions where the statement continues:

```nova
// 1. После висящего бинарного оператора
ro total = a +
            b +
            c

// 2. Внутри открытых () [] {}
ro user = User {
    name: "alice",
    age: 30,
}

// 3. Перед .method() (chain)
ro result = list
    .filter(|x| x > 0)
    .sum()

// 4. Перед ? (error propagation)
ro user = find_user(id)
    ?

// 5. Перед else / else if (продолжение if-выражения)
ro label =
    if s is Origin { "at-origin" }
    else if s is Circle { "circle" }
    else { "square" }
```

**Binary operators — at the end of the line** (Go-style), not at the start:

```nova
ro total = a +              ✅
            b
ro total = a
          + b                 ❌ парсится как унарный +b
```

Details — [D49](decisions/03-syntax.md#d49).

## Numeric literals

```nova
// Целые
1
1_000_000_000              // разделитель `_` между цифрами
0xFF_FF_FF_FF              // hex (любой регистр)
0b1010_0001                // binary
0o755                      // octal

// Float
1.5
1_234.567_89
1e10                       // научная нотация
1.5e-3
```

**Default types** without context: `int` for integers, `f64` for floats. With
an annotation/context — the context type is used:

```nova
ro x u8 = 200             // 200 это u8
ro arr []f32 = [1.0, 2.0]
```

A literal takes the type of its position only when its exact value is representable there, and
its form sets its kind ([D489](decisions/02-types.md#d489)): an integer goes to an integer type
within range and to a float when exact; a fractional one to floats only (`2.0` in `int` is an
error); a character to `char` only.

**Type-suffixes (`100u32`, `1.5f32`) are not introduced.** For rare
disambiguation cases — an `as`-cast: `100 as u32`, `0xFF as u8`.

**The `_` separator is allowed only between digits**, not consecutively, not
at the start/end, not right after a prefix (`0x_FF` ❌), not around the dot
or `e`. Details — [D44](decisions/03-syntax.md#d44).

## Type annotations — the "name type" form, without a colon

Unlike TypeScript/Rust (`name: Type`), Nova does not use `:` as the
name/type separator — only a space, `name type`:

```nova
fn save(u User, amount money) Fail Db -> ()    // параметры
ro users []User = []                            // ro
type User { id u64, name str }                   // поля типа
for id u64 in ids { ... }                        // for-loop
```

`:` is not used for types in Nova at all — only as a **key-value separator**
in literals:

```nova
ro alice = User { id: 1, name: "alice" }       // record-литерал
ro cfg = { "host": "localhost", "port": 8080 } // dict-литерал
```

## Re-binding a name — `ro x = …` once more

Declaring the same name again in the same block with the full form
`ro`/`mut`/`consume x = …` is allowed: each declaration is a new variable with its
own type and mode; the old one is unreachable further down. The right-hand side
still sees the old one (`ro x = x + 1` reads the previous `x`). A bare `x = v`
remains an assignment to a `mut` variable, not a new name.

```nova
ro input = read_line()
ro input = parse_request(input)?     // str → Request, прежний input ниже недоступен
mut work = work                      // «разморозка» ro → mut

consume conn = PlainConn.connect(addr)?
consume conn = conn.upgrade()        // ✓ upgrade — consume-метод: старый conn уже потреблён
```

One restriction: a consume variable cannot be shadowed while its obligation is
live — the value would be lost silently (`E_REBIND_LIVE_CONSUME`). Consume the old
value before re-binding (like `upgrade` above — by the right-hand side itself) or
give the new one a different name. Details — [D347](decisions/03-syntax.md#d347).

## Return: `->` is mandatory, `()` is optional

```nova
fn compute(x int) -> int => x * 2    // явный тип возврата
fn log_event(e Event) Log            // -> () можно опускать
fn save(u User) Fail Db            // эффекты + dropped -> ()
```

## Closure: light `|...|` and full `fn(...)`

Nova has two closure forms ([D22](decisions/03-syntax.md#d22-closure-light--и-full-fn)):

**closure-light** — a compact untyped form, the body is a bare expr or block:
```nova
ro inc   = |x| x + 1
ro zero  = || 0
ro block = |x| { ro y = x*2; y + 1 }
ro any   = |_| 0                            // wildcard

list.filter(|x| x > 0)
list.fold(0, |acc, x| acc + x)
m.get_or_insert("k", || 0)
```

`|...|` is valid **only when the context unambiguously determines the
signature** (a fn-call parameter, an annotated `ro` binding, a return
position, first-use inference). Without context — switch to `fn(...)`.

**closure-full** — a typed form, identical to a named fn without a name.
The body `=> expr` or `{ block }`:
```nova
ro typed    = fn(x int) -> int => x * 2
ro block    = fn(x int, y int) -> int { ro z = x+y; z * 2 }
ro with_eff = fn(req Request) Db Log -> Response { process(req) }
```

Effects in closure-light are **not written** — they are inherited from the
ambient effect set (= the enclosing function's effects ∪ active
`with`-blocks). If a closure body uses an effect unavailable in the parent —
compile error. closure-full declares effects explicitly, like a named fn.

A WRITTEN empty effect row on a closure-full (`fn(x T) -> R { ... }`) declares
"nothing": the closure is judged as a function body of its own, and the
enclosing function's effects do not enter its row (D22 amendment of 2026-12-01,
owner's decision). An absent effect position means the same empty row: the
body is checked by D62 against its own row (a direct effect not declared is an
error, a transitive one is an error under `--strict-effects`). The short form
`|a| a + 1` is untouched -- its effects are inferred fully automatically. An
empty row in a function TYPE is different: there it is a
minimum and admits any compatible value ([D448](decisions/04-effects.md#d448-эффекты-в-сигнатуре--нижняя-граница-совместимость-типов-функций-по-включению)).

## Trailing — a block/function argument after the call parentheses

If the last parameter of a function is of functional type, the argument can
be moved out of the call's `()` into one of two forms:

**trailing-block** — for callbacks **without parameters** (DSL):
```nova
with_timeout(2.seconds()) {
    Db.exec(sql`UPDATE counters SET v = v + 1`)
}

retry(3) {
    Net.get(url)
}
```

**trailing-fn** — for callbacks **with parameters**, syntax
identical to closure-full without a name:
```nova
list.filter() fn(x) => x > 0
list.fold(0) fn(acc, x) { acc + x }
list.map() fn(s str) -> Result[int, ParseError] { parse(s)? }
```

**Rules:**
- `{` (for trailing-block) or `fn` (for trailing-fn) on the same
  line as `)`. A line break is forbidden.
- `()` are mandatory (even empty).
- The last parameter's type is functional.
- One trailing per call.
- `|...|` (closure-light) **in a trailing position is forbidden** —
  pass it via args (`f(|x| body)`) or use `fn(...)`.

`spawn` is a keyword construct, not a function, so it does not obey
the D43 rule. Its syntax is described separately below.

**When trailing-fn vs closure-light in args:**
- `f(|x| body)` — more compact for one-liners.
- `f(args) fn(x) { ... }` — better for long bodies with bindings;
  visually marks "this is a block argument to the call".

Details — [D22](decisions/03-syntax.md#d22-closure-light--и-full-fn),
[D43](decisions/03-syntax.md#d43-trailing-block--без-params-fnp-body-с-params).

## Function body: `=>` for an expression, `{}` for a block

Two **mutually exclusive** ways:

```nova
// expression-body — ровно одно выражение
fn double(x int) => x * 2                    // -> int выведен (D45)
fn classify(n int) -> str => match n {       // -> str для ясности
    0 => "zero"
    n if n > 0 => "positive"
    _ => "negative"
}

// block-body — несколько шагов; последнее выражение = значение блока
fn next_pow2(n int) -> int {                 // -> int обязателен
    if n <= 1 { return 1 }
    mut p = 1
    while p < n { p *= 2 }
    p
}
```

**The `-> T` rule — two different levels, don't confuse:**

1. **Grammar (a compile error if violated).** In a **block-body**
   (`{ ... }`) `-> T` is **mandatory**, if the type is not `()` — the compiler
   does not infer the type from the block (`return_type_c` does inference only
   for an Expr body; for a Block body without an annotation — `()`, see "What
   was rejected" in [D45](decisions/03-syntax.md#d45)). In an
   **expression-body** (`=> expr`) `-> T` is **always optional** — the type
   is inferred from the body. `-> T` mandatory everywhere — a consciously
   rejected option (noise for trivial one-liners).
2. **Style-guide (a linter warning, not a compile error).** For
   **`export` functions** (public API) it is recommended to write `-> T`
   explicitly, even in an expression-body — the linter warns if omitted. That
   is documentation and contract stability, not a grammar
   requirement: `export fn f(x int) => x * 2` without `-> int`
   **compiles**, but gets a lint warning.
   For private functions and tiny helpers (getters, predicates,
   constructors) — omitting is fine, no warning is emitted.

**Indentation is not significant.** `fn f() => stmt1; stmt2` or a multiline
without `{}` — an error. If there is more than one step — `{}` is mandatory.

**If the `=>` body is a record literal, the type is named exactly once** —
not TIMTOWTDI (two equivalent ways), but the only correct spelling
for each of the two states of the signature (Plan 51 Ф.2, "removes
the only live TIMTOWTDI in the spelling of record literals"):

```nova
// -> T опущен → тип обязан быть в литерале
fn Duration @plus(other Duration) => Duration { nanos: @nanos + other.nanos }

// -> T присутствует → в литерале имени типа быть НЕ должно
fn Duration @plus(other Duration) -> Duration => { nanos: @nanos + other.nanos }
```

Both variants write the same function, but are not interchangeable — each
signature state (with or without `-> T`) has exactly one
allowed literal form. Mixing is forbidden by the compiler in both
directions:

- `-> Duration => Duration { ... }` (the type in the signature AND in the
  literal) — a compile error:

  ```
  error: redundant type prefix on record literal — the return type
  `-> Duration` already declares it; write `=> { ... }`
  ```

- `=> Duration { ... }` without `-> Duration` in the signature, if the type
  is needed also outside (`export`, non-obvious inference) — the linter
  requires an explicit `-> T` (see the style-guide rule above); there is no
  grammar-level error here, but there is no ambiguity either — the type is
  always the single source of truth.

`-> Self` resolves to the receiver's type — the same rule: `-> Self =>
Counter { ... }` in a `Counter` method is also redundant (redundant type
prefix). Sum-coercion (`-> Shape => Circle { ... }`, a literal of a different
name than the return type) is not affected by this rule — there the literal's
name must remain, because `Circle ≠ Shape`.

Details — [D40](decisions/03-syntax.md#d40), [D45](decisions/03-syntax.md#d45).

## Operator overloading

Standard operators automatically call methods with fixed names:

```nova
fn Duration @plus(other Duration) => Duration { nanos: @nanos + other.nanos }
fn Duration @times(n i64) => Duration { nanos: @nanos * n }

ro total = 1.hour() + 30.minutes()       // вызывает @plus
ro triple = 5.seconds() * 3              // вызывает @times
if elapsed > 1.second() { ... }           // вызывает @compare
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

`==`/`!=` — via `@equal` (the `Equal` protocol, `!=` is derived by negation; on a user sum or value record without `Equal` — neither `#impl(Equal)` nor its own `@equal` — it is the error `E_EQ_WITHOUT_EQUAL`, while a heap record without `Equal` compares by identity, [D363](decisions/03-syntax.md#d363-operator-dispatch-via-protocols--замена-magic-methods-plan-918b)); `<`/`<=`/`>`/`>=` — via the single `@compare(o) -> int` (the `Compare` protocol, memcmp-style: `< 0` / `0` / `> 0`). **No `@equal` but a `@compare` — equality comes from there:** the `Equal` protocol carries the default body `@equal(o) => @compare(o) == 0` (`std/prelude/protocols.nv`), so a type that declares only `@compare` is compared by it under `==`, not field by field (measured 2026-09-16 with three probes; the analysis is in [D183](decisions/02-types.md#d183-canonical-comparison-protocols--default-method-bodies-plan-918a), the "known limitations" section there). The protocols are ORTHOGONAL: `Compare` does NOT embed `Equal`; the default body sits on `Equal` itself. Indexing `a[i]` / `a[i] = v` — `@index` / `mut @index` (the `Index[K, V]` / `MutIndex[K, V]` protocols, D240); slice indexing `a[x..y]` — the same `@index`, overloaded by parameter type: `x..y` (half-open, does not include `y`) is lowered by the compiler into `Range { start: x, end: y }`, and `a.index(r Range)` is called — on `[]T`/`str` it returns a view without copying (`std/collections/vec/slice.nv`, `std/runtime/string/slice.nv`). `&&`/`||` are **not overloadable** (short-circuit
semantics). **The bitwise family — a `bit` prefix, and `~` separate from `!`** (D46-amendment 2026-07-27, plan [234](../docs/plans/234-bitwise-operator-family.md)): `&`/`|`/`^` → `@bitand`/`@bitor`/`@bitxor` (the former `@and`/`@or`/`@xor` are retracted — they read as LOGICAL, though the logical `&&`/`||` are not overloadable at all); `~a` → `@bitnot()` — bitwise complement, overloadable by user types (`~x == -(x+1)` on signed), whereas `!a` stays LOGICAL and (D46-AMEND 2026-08-02) is not overloadable at all — only `bool`, `@not()` is retracted. Compound assignments: `+=`/`-=`/`*=`/`/=` and (D46-amendment (C), plan 234 Ph.2a) `&=`/`|=`/`^=`/`<<=`/`>>=` — desugar into `a = a <op> b`, no separate operator methods. Custom operators (`:+`, `<>`) are not allowed. Details —
[D46](decisions/03-syntax.md#d46).

## Mathematical operations on numeric types

Standard mathematical functions on `f64` / `f32` / `int` are declared
as **instance methods** via `@`, not as static `Math.sin(...)`.
This is consistent with D35 (methods are the main mechanism for type-bound
functions) and gives chain-friendly formulas:

```nova
ro r = (x * x + y * y).sqrt()
ro phi = im.atan2(re)
ro dist = a.hypot(b)
ro s = (theta + offset).sin()
```

**The standard set on `f64` (prelude):**

| Category | Methods |
|---|---|
| Roots and powers | `@sqrt()`, `@cbrt()`, `@pow(exp f64)` |
| Trigonometry | `@sin()`, `@cos()`, `@tan()`, `@asin()`, `@acos()`, `@atan()` |
| `atan2` (two-arg) | `@atan2(x f64) -> f64` (`y.atan2(x)`) |
| Hyperbolic | `@sinh()`, `@cosh()`, `@tanh()` |
| Exponential / log | `@exp()`, `@exp2()`, `@ln()`, `@log10()`, `@log2()` |
| Norm / distance | `@abs()`, `@hypot(other f64)` |
| Rounding | `@floor()`, `@ceil()`, `@round()`, `@trunc()` |
| Min / clamp | `@min(other f64)`, `@max(other f64)`, `@clamp(lo f64, hi f64)` |
| Predicates | `@is_finite()`, `@is_nan()`, `@is_infinite()` |

On `int` the set is limited: `@min`, `@max`, `@clamp`, `@compare`.

**Names worth noting:**

- **`@hypot(other)`** / **`@atan2(x)`** — two-argument functions;
  the second argument comes as a parameter; the receiver is the first
  argument by mathematical convention (`y.atan2(x)`, `a.hypot(b)`).

**Static functions on the type** for cases with no natural receiver:

```nova
f64.PI                   // константа
f64.E                    // константа
f64.NAN                  // константа
f64.INFINITY             // константа
f64.try_parse(s str) -> Option[f64]
```

## Naming conventions

| What | Style | Example |
|---|---|---|
| Types, effects, protocols, sum variants | **PascalCase** | `User`, `HashMap`, `Db`, `Hash`, `Some` |
| Generic parameters | **PascalCase, single-character** | `T`, `K`, `V`, `E` |
| Functions, methods (`@name`), parameters, fields | **snake_case** | `parse_url`, `@deposit`, `user_id`, `created_at` |
| Constants (`const`) | **SCREAMING_SNAKE_CASE** | `MAX_PAYLOAD`, `DEFAULT_TIMEOUT` |
| Modules | **snake_case** via dots | `module admin.audit`, `module std.duration` |

**Acronyms — PascalCase, not UPPERCASE.** `Db`, not `DB`. `Http`, not `HTTP`.
`Json`, not `JSON`. `Url`, not `URL`. Rule: an acronym is an ordinary word.

**Where a module name comes from — it is not arbitrary.** The source root is either
the package itself or its `src` folder (`[lib] src` accepts only `"."` and `"src"`;
a third value is rejected by the compiler). The word `src` never enters a module name.
Module name = root name + the folders on the path from the root: in package `http` the
file `src/server/router.nv` declares `module http.server`. Files lying directly in the
root are ONE module named after the root, and see each other without imports. For an
application without a library name the root is called after the folder that owns
`src`: `examples/flagship/http_proxy_chain/src/*.nv` → `module http_proxy_chain`,
`src/app/*.nv` → `module http_proxy_chain.app`. Details —
[D78](decisions/07-modules.md) (rev-6).

**Reserved method names** (operator overloading, [D46](decisions/03-syntax.md#d46)):
`@plus`, `@minus`, `@times`, `@div`, `@rem`, `@neg`, `@bitand`, `@bitor`,
`@bitxor`, `@bitnot`, `@shl`, `@shr`, `@equal`, `@compare`, `@index`.
(`@not` RETRACTED 2026-08-02 — `!` is no longer overloadable.)
Do not use them for other purposes.

**Contract conventions:**
- `T.new(...)` — the standard constructor; `T.from(v X)` — the name
  convention of the constructor-conversion ([D73](decisions/08-runtime.md#d73); this is exactly a
  naming convention, no protocol mechanics behind it);
  `T.from_X(...)` — a domain constructor when `from(v)` does not convey
  the meaning (`from_secs`, `from_polar`, `from_imag`).
- `@to_X()` — transformation into a new owning value, when a view
  (zero-copy) does not exist in principle (`to_str()`, `to_upper()`,
  D410). `consume @into_X()` — a consuming ownership transfer
  (`into_str()`, `into_raw()`, D131). A universal `v.into()`
  (Rust-style, target type from context) does **not** exist in Nova — only
  concrete named methods.
- **Linearity is inherited by the container** ([D156 amendment,
  2026-08-04](decisions/02-types.md#d156)): if the element is a must-consume
  type, the collection is must-consume too. A `Vec[T consume]` must be
  consumed — by a taking traversal (`for consume`), by passing it on, or by
  returning it; there is no "is the container empty" check, because emptiness
  is only known at run time. The form `Vec[T consume Cleanup[E]]` declares its
  own cleanup that walks the elements and, per
  [D432](decisions/02-types.md#d432), becomes affine — you may forget it, the
  compiler inserts the call. A newtype over a must-consume type (`type Tx2 Tx`)
  is the same one-value wrapper and must-consume too (amendment 2026-10-03).
- **An empty `Vec` and an empty slice allocate nothing** ([D232 amendment
  2026-09-24](decisions/02-types.md#d232-vect--nova-native-generic-growable-array)): `Vec[T].new()`
  and a zero-length `[]T` have a null data pointer and `cap == len == 0`; memory is allocated only
  on the first `push` / `reserve` / `cap(n)`. At `len == 0` the pointer carries no data contract:
  it is never dereferenced or handed to `memcpy` as a source; across FFI emptiness is the pair
  `(NULL, 0)`. An empty `str`'s pointer is unspecified (the `""` literal is interned); judge it by
  `byte_len()`.
- **A plain `[T]` admits only ordinary types** ([D156 amendment,
  2026-09-24](decisions/02-types.md#d156)): a must-consume type is substituted only into a
  `[T consume]` parameter, whose body the compiler checks strictly. A container is declared
  `type Vec[T consume]`; its methods that drop or duplicate elements are written with a plain
  `[T]` and are simply unavailable for a must-consume element. In such a type a plain-`[T]`
  method may not take `consume x T`: the consuming form is written once, with `[T consume]`
  (`E_CONSUME_PARAM_UNBOUNDED`, amendment point 6, 2026-09-25). A method may have a pair of
  forms that differ only by the marker -- a general `[T consume]` and a fast plain `[T]`: an
  ordinary `T` takes `[T]`, a must-consume one `[T consume]`, and the results must agree (point 7,
  [D464 amendment 2026-09-25](decisions/10-overloading.md#d464--бáунд-как-фильтр-отбора-отсев-без-ранжирования-2026-08-16)).
  Order (point 8): `for consume x in v` goes from the first element to the last, while a
  `Cleanup` container's cleanup goes from the last to the first, LIFO like `defer` (D161).
- **Auto-`@cleanup` frees ONE binding form, not everything except a list**
  ([D432 amendment 2026-08-21](decisions/02-types.md#d432), registry 221.1
  #672). The s.2 exemption lifts the obligation only from `consume X = e;`
  with a single `Ident` pattern -- the one form the codegen actually arms a
  cleanup for. The rule is stated through the binding's PROVENANCE rather than
  as a list of exceptions, so that the next binding form added to the language
  falls under the norm by itself instead of leaking until somebody remembers
  to list it. The consume obligation is raised for a consume parameter, for
  `while Pat = expr`, for a consume scope's result binding, and for a typed
  closure or handler-op parameter alike.
- **The alias rule follows a ro place into a TUPLE ELEMENT**
  ([D246 amendment 2026-08-23](decisions/02-types.md#d246), registry 221.1
  #717 hole 1). A place rooted in a ro name carried in a tuple element is
  judged against THAT ELEMENT's declared type, not against the tuple as a
  whole: `fn wrap(v []int) -> ([]int, int) => (v, v.len())` is
  `E_READONLY_COERCE`, and the canon is `-> (ro []int, int)`. Measured before
  the rule existed: the caller wrote `pair.0[0] = 999` and the write landed in
  the frozen source. An element declared `ro`, an element holding a fresh value
  (a call, a literal, a constructor), and a fully-stack element are exempt
  exactly as they are in the bare return position -- the same check judges both.
- **`ro` infects by alias only**
  ([D246 amendment 2026-08-21](decisions/02-types.md#d246), registry 221.1
  #717). A local whose value is a place rooted in a ro name (`ro al = v`,
  `ro f = v.field`, `ro e = v[i]`) is itself ro and cannot be returned under a
  non-`ro` return type -- branch tails of `if`/`match` included. A local bound
  to a FRESH value (a call result, a literal, a constructor, `.clone()`) is an
  ordinary local, however non-mutable its binding is.
- **Named tuple: built by position, destructured by name**
  ([D215/D222 amendment](decisions/02-types.md), 2026-08-05).
  `Vec3(1.0, 2.0, 3.0)` — construction is positional; the named form exists
  only for fields with a default (the general D102 rule). Destructuring — the
  curly form `{ x, y }`; the round `(a, b)` on a named tuple is forbidden: its
  field names are part of the contract, and a by-order unpack would silently
  break under a legitimate reordering of the fields.
  **Field defaults come LAST ONLY**
  ([D482](decisions/02-types.md#d482-ex-d478-renumber-2026-09-20-умолчания-только-в-хвосте-решение-владельца-2026-09-14),
  owner's decision 2026-09-14): `type BadOrder(a int = 7, b int)` is a compile
  error, exactly as `fn g(x int = 0, y int)` is under D102. Until then the D215
  amendment EXPLICITLY PERMITTED alternation, so D482 retracts a grant rather
  than filling a gap. The reason is not tidiness: the arity check judges the
  COUNT of arguments, and counting tells a bound field from an unbound one only
  while defaults form a suffix.
- **Anonymous type with NAMED components**
  ([D469](decisions/02-types.md#d469), owner decision 2026-09-04):
  `fn loc() -> (file str, line int)`. Fills the last empty cell of the grid of
  forms — a name on the TYPE and names on the FIELDS are two independent axes,
  and the combination "no type, fields named" was missing until now. The point
  shows on multi-value returns: `-> (str, int)` makes the caller remember the
  ORDER, `-> (file str, line int)` names the meaning in place and survives a
  reordering. Identity is STRUCTURAL and includes the component names:
  `(file str, line int)` and `(path str, line int)` are different types. Access
  by name (`l.file`), destructuring by the curly form, positional construction —
  all by the general rules of forms. **The form did NOT exist in the language
  before this block** (measured: `expected ')', got identifier`), so the block
  introduces it rather than describes it.
  **A detail brought into line 2026-09-04 (owner decision).** This page was
  right all along; it was D102 itself that diverged: its rule 2 said "a
  parameter without a default binds positionally **or** by name", and on that
  basis the D215 amendment declared itself in conflict with D102 while agreeing
  with it. D102 now says what this page says: **required — positional, defaulted
  — by name**. The same decision removed the example `ro Point(x, y) = p`
  (`03-syntax.md`): destructuring does not name the type — `(x, y)` for the
  positional form, `{ x, y }` for the named one, exactly as the line above says.
- **Three levels of ownership strictness, two of them available on a type**
  ([D447](decisions/02-types.md#d447), 2026-08-05): an ordinary type copies
  freely; `type X consume` — must-consume, has to be used up on every exit path
  ([D133](decisions/02-types.md#d133)); `#no_copy type X` — **affine: cannot be
  bound to a second name, but may be forgotten**. The third form covers the case
  where an obligation to consume is meaningless — a value holding a counter
  allocates nothing and has nothing to close, yet must not be copied, because
  every copy would become a separate counter. The trait is **declared, not
  inferred**: a structural check would see a plain number inside and conclude
  "safe to copy" — the semantics contradict the field layout.
- `Display`/`@display(mut f Fmt)` — string representation for
  `${expr}` interpolation; a bare `${x}` needs `#impl(Display)`
  ([D422](decisions/02-types.md#d422), [D186](decisions/02-types.md#d186)).
- `@hash()` — hash, `@clone()` — copy, `@iter()`/`@next()` — iterator.
- **Error names** ([D30](decisions/03-syntax.md#d30)) — with a type / domain:
  `ParseComplexError`, `ParseIntError`, `DbError`, `OverflowError`.
  Do not use generic `ParseError`, `ValueError`, `Exception` —
  import collisions, ambiguity for AI.

The `@as_X()`, `@is_X()` convention is **not introduced** — it duplicates
existing mechanisms:
- `@as_X()` duplicates the `as` keyword (D54) for cheap casts or
  `X.from` for nontrivial ones.
- `@is_X()` duplicates `v is X` (D54): for sum types and `any`
  the `is` operator works directly (`shape is Circle`, or qualified
  `shape is Shape.Circle` -- the qualifier must name the value's sum, D54 amendment
  2026-10-01,
  `arg is int` for `arg any`). To extract the variant value
  with a binding — `if X(n) = v` (D34).
- Field privacy — the `priv` modifier; the `_`-prefix for "privacy by
  contract" is not used in Nova (details —
  ["Visibility: export"](#видимость-export-для-публичных-деклараций) below).
- Test names — natural-language strings: `test "insert and get"`,
  not `"test_insert_and_get"`.

### Reserved identifiers

Besides the grammar keywords, Nova has identifiers with special
semantics known to the compiler. They can be locally overridden,
but that is an anti-pattern (the linter warns).

**Special types:**
- `Self` — referential type, refers to the receiver type of a method or the
  type satisfying a protocol ([D66](decisions/02-types.md#d66)).
  Valid in any type context.
- `any` — the top type for runtime type-check ([D54](decisions/03-syntax.md#d54)).
- `never` — the bottom type for non-returning functions.

**Prelude types:**
- `Option[T]`, `Some(v)`, `None` — sum type
- `Result[T, E]`, `Ok(v)`, `Err(e)` — sum type
- `Error` — the record `{ msg str }` for `throw err`
- `RuntimeError` — sum of bottom-level runtime errors
- `RuntimeNoneError` — unit type, thrown via `expr!!` on `Option` ([D85](decisions/04-effects.md#d85))
- `Effect[E]` — first-class type of an effect handler
- `Display` — protocol with the instance method `@display(mut f Fmt)`,
  string representation ([D422](decisions/02-types.md#d422))

**Standard effects:**
- `Fail[E]`, `Fail` — the failable effect
- `Io`, `Net`, `Db`, `Fs`, `Time`, `Random`, `Log`, `Trace` — the main ones
- `Ask[T]` — Reader-style context
- `Alloc[R]` — allocation in a region
- `Detach` — the marker of fire-and-forget tasks ([D50](decisions/06-concurrency.md#d50)).
  Blocking calls and real-time — **not effects**, but function attributes:
  `#blocking` (offload to a threadpool) and `#realtime` (forbid
  parking/alloc in the body) — D172.

**A function can learn where it was called from** — the prelude record
`CallerLoc` plus the built-in `caller_loc()`
([D468](decisions/08-runtime.md#d468)). Without them a diagnostic wrapper
reports ITSELF rather than the culprit: `assert` and contracts get their
location from the compiler, a hand-written `ice()`/`expect()` door could not.

The call site arrives through an ORDINARY parameter with a default — there is no
attribute and no hidden channel:

```nova
type CallerLoc { file str, line int }     // in the prelude
fn caller_loc() -> ro CallerLoc           // built-in

export fn ice(msg str, loc CallerLoc = caller_loc()) -> never { … }

ice("bad")          // loc = the location of THIS call
```

`caller_loc()` means "the location of this expression", and a default is
substituted AT THE CALL SITE — which is why the parameter ends up holding the
caller's line and not the declaration's. One rule, no modes. It carries no
effect, so it can be used in `-> never` doors, and it costs nothing at run time:
there is no actual call, only a constant pointer to a static record.

**Inside a function that HAS a `CallerLoc` parameter, `requires`, `assert`,
`debug_assert`, `panic` and `throw` use it automatically** — you do not repeat
it on every line; `throw` records it as the failure's `site`. **`ensures` is
the deliberate exception:** a broken postcondition is the function's own bug —
the caller cannot cause one even in principle — so it keeps naming itself, the
way every contract language assigns blame (Eiffel, D, Ada). One phrase instead
of a table: what speaks about the INPUT or outward points at the caller;
`ensures` speaks about the function's own OUTPUT. Two such parameters are
refused by name. To point somewhere that is not your own parameter, pass it
explicitly: `requires cond, "msg", loc`, `assert(cond, loc)`, `panic("…", loc)`.

**The chain is forwarded BY HAND.** A wrapper whose own caller should be blamed
passes `loc` on:

```nova
fn ensure(ok bool, loc CallerLoc = caller_loc()) -> () {
    if !ok { ice("assertion failed", loc: loc) }   // by NAME (D102); omit it and ice() names THIS line
}
```

Both readings are literal and the difference is visible in the text. Nova
follows C# and Swift here rather than Rust: no implicit propagation, and so no
hidden parameter for the type system to carry. The price is named: forwarding is
the author's discipline, and the compiler will not remind you.

The message keeps both places, so the wrapper's own bug stays findable:

```
caller.nv:17: assert failed: text (cond) [in ice at diag.nv:129]
```

**Primitive types (lowercase, an exception to the PascalCase rule):**
- `int`, `uint`, `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`
- `f32`, `f64`
- `str`, `bool`, `char` (a byte is `u8`, there is no separate `byte` type)

**A `char` literal uses single quotes, and a control character is written ONLY
as an escape:**

```nova
ro a = 'x'
ro nl = '\n'          // a newline -- only this way
ro bs = '\\'
ro emoji = '\u{1F600}'
```

Inside `'…'` exactly `\n`, `\t`, `\r`, `\0`, `\'`, `\"`, `\\`, `\u{…}` are
recognised and nothing else. **A raw control character typed into the source as
itself (a tab, a newline) is an error, `E_CHAR_RAW_CONTROL`**: the eye cannot see
it, so `'<tab>'` and `'<space>'` read the same. See
[D481](decisions/03-syntax.md#d481).

Details — [D30](decisions/03-syntax.md#d30), [D46](decisions/03-syntax.md#d46), [D47](decisions/07-modules.md#d47).

## Visibility: `export` for public declarations

`export` before a declaration = public (visible outside the module).
Without `export` = private (visible only inside the module).

Applied uniformly to **types**, **functions**, **methods**,
**constants**, and **protocols**.

A public declaration may not name a private type in its signature or in a public field
(`E_PRIVATE_TYPE_IN_PUBLIC`, D47 amendment 2026-10-01): another module would get a value of a type
it cannot name. Export the type or narrow the declaration.


```nova
module account

export type Account {                    // публичный тип
    ro owner str
    balance money
    priv internal_id u64                 // field-level priv (D220):
}                                          // поле недоступно снаружи

export type Job priv {                   // priv на типе — поля module-private
    mut name str                          // by default (D281)
}

type InternalState { ... }               // приватный тип

export const ACCOUNT_MIN_BALANCE money = 0
export const RETRY_LIMIT = 3             // тип НЕОБЯЗАТЕЛЕН и выводится (D184);
                                           // в std эта форма основная — 157 против 61
const INTERNAL_TIMEOUT_MS int = 5_000    // без export уже module-private (D47);
                                           // `_`-префикс не нужен, тут не поле

export fn Account.new(owner str) -> Account => ...      // публичный конструктор
export fn Account @balance() => @balance                // публичный метод
fn Account @validate(amount money) => amount > 0       // приватный helper

export type Hash protocol {
    @hash() -> u64
}
```

**An exported module-level VALUE is written qualified, and only qualified.**
`export ro NAME = …` with a bare name is not a form of the language
(`E_EXPORT_RO_UNQUALIFIED`): such a name was silently dropped from the module's
exports, and the failure surfaced in someone else's file as `undefined
identifier`. The canonical spelling is `export ro Type.NAME Type = …` (amendment
to [D200](decisions/02-types.md#d200)); if the value is meant to stay
module-private, just drop `export` -- a private `ro NAME = …` is ordinary:

```nova
export ro Cfg.DEFAULT Cfg = build()   // ok -- exported form is qualified
ro cache_root str = compute_root()    // ok -- private form, bare name
export ro cache_root str = compute_root()   // error: E_EXPORT_RO_UNQUALIFIED
```

**Initialization order of module-level values.** Module-level `ro`
initializers run once before `main` in DEPENDENCY order, not declaration
order: a value whose name another initializer reads is computed first. A
dependency cycle (a self-read included) has no order and is
`E_MODULE_INIT_CYCLE` ([D184, amendment 2026-09-30](decisions/03-syntax.md)):

```nova
ro second = first + 1        // ok -- first is computed first
ro first = three()
ro a = a + 1                 // error: E_MODULE_INIT_CYCLE (a -> a)
```

**Record fields:** without `priv`, fields of an `export` type are public by
default (D47). Privacy — the `priv` modifier (`priv`/`priv(type)`/`priv(file)`,
D220 + D281) on a **field** (`priv internal_id u64`) or on a **type**, setting
the default for all fields (`type Job priv { ... }`) — a field is physically
unavailable outside, the compiler checks it. The `_`-prefix as
"privacy by contract" is not used in Nova — privacy
only compile-time, via `priv`.

**The visibility scale in full** ([D457](decisions/02-types.md#d457)), narrow to
wide: `priv(file)` — this file only · `priv` / no modifier — the module, i.e. all peer
files of the folder · **`priv(package)` — every module of its own package, nothing
outside** · `export` — outside the module. The `priv(package)` step is what Rust calls
`pub(crate)`; we say it from the other side, "private up to the package boundary", and
stay in the `priv(<scope>)` family.

**Canonical field access — same-name property methods via
arity-based overloading** (D84 + D117):
read `@x() -> T` (0 arguments), write `mut @x(v T) -> @` (in a method without `mut @` the fields of `@` are read-only -- `E_READONLY_FIELD`, D35 amendment 2026-10-02 -- and a mutating method on a field chain of `@` (`@items.push(x)`) is `E_PARAM_NOT_MUT`, no `#share` exception; a `*mut` field is the wall, D35 amendment #1636)
(1 argument, fluent — receiver return automatic, D409, no need to write
`return @`/`=> @` in the body):

```nova
// Job — тот же priv-тип, что выше. Код ниже — внутри module account:
// снаружи модуля record-литерал `Job { name: ... }` — E_PRIV_FIELD_INIT
// (module-private поле нельзя инициализировать литералом извне), нужен
// export fn Job.new(...).

fn Job @name() -> str => @name           // getter — 0 аргументов
fn Job mut @name(v str) -> @ { @name = v }    // setter — 1 аргумент, возврат @ автоматический

mut j = Job { name: "build" }
j.name()            // getter — "build"
j.name("deploy")    // setter — переприсваивает и возвращает @
    .name("test")    // fluent-chain: сеттер можно вызывать цепочкой
```

**Overload sets that differ only by parameter MODE are resolved by dominance, never by a score** (D84 mode axis; implemented 2026-09-02, registry 857). A candidate wins only if it is no less specific in every position and more specific somewhere: `consume` > `mut` > `ro`. This rule CHOOSES among overloads; what a single `mut` parameter accepts is D326's (a temporary of a heap type is legal, of a value type `E_MUT_ARG_NOT_MUTABLE`). When two candidates vary in opposite directions -- say `f(consume a, b, c)` against `f(a, mut b, mut c)` -- neither dominates, and the call is refused with `[E_OVERLOAD_AMBIGUOUS_MODE]` listing the candidates. There is no silent pick: before that date such a call compiled and quietly ran one of the two.

`get_x`/`set_x` pairs — **not the canon** (there are 0 of them in std).
`with_x(v)` — a different operation (a copy with a replaced field, not
mutating the original). All new std code is written in the
accessor-convention paradigm.

Details — [D47](decisions/07-modules.md#d47), [D29](decisions/07-modules.md#d29) (modules).

## Type declarations

| After `type Name` comes | What it is |
|---|---|
| `enum` | sum-type (D406; `enum` is a contextual identifier marker, not a lexer keyword) |
| `set` | type-set — a generic bound by membership in an explicit list of types (D310; also contextual) |
| `(` | tuple structure |
| `{` | record structure |
| `alias` | alias |
| identifier/type | newtype |
| nothing | unit type |

```nova
// newtype — type X Y, новый тип, типизированно отличный от Y
type UserId u64
type Email str

// alias — type X alias Y, для длинных дженериков
type StringMap[V] alias HashMap[str, V]

// record (форма сразу после имени, без `=`)
type User { id u64, name str }

// позиционная структура
type Point(f64, f64)

// unit-тип
type Marker

// sum-type — обязательный маркер enum (D406)
// inline — | разделяет варианты, перед первым не нужен:
type Color enum Red | Green | Blue

// многострочный — | обязателен у КАЖДОГО варианта, включая первый:
type Shape enum
    | Circle { radius f64 }
    | Square { side f64 }
    | Triangle { a f64, b f64, c f64 }

type Result[T, E] enum Ok(T) | Err(E)
type Option[T] enum Some(T) | None
```

`enum` — a marker in the type grammar, valid in any type position, not
only in `type X enum ...`: a parameter (`fn job(a enum A | B)`), a return
(`fn parse() -> enum Ok(int) | Err(str)`), a field, a binding. The named form
(`type Foo enum A | B`) — just declaring a name for the inline
type expression `enum A | B`, one grammar.

Sum variants can have numeric discriminants with auto-increment:

```nova
type ExitStatus enum Ok | Failure | Critical              // 0, 1, 2 (auto)
type ErrorCode enum
    | NotFound       = 404
    | Unauthorized   = 401
    | InternalError  = 500
type Bit u8 enum Off = 0 | On = 1                          // явный базовый тип
```

> ⚠ **`type X <base> enum …` (explicit base type) not yet implemented** —
> parser drift, see [Plan 105](../docs/plans/105-sum-type-explicit-base.md).
> Only the forms without a base type work (implicit `int`).

Details — [decisions/02-types.md → D406](decisions/02-types.md#d406-sum-type-синтаксис-enum-маркер),
revision [D52](decisions/02-types.md#d52).

### Sum-type variants — the same three forms as a top-level type

Each sum-type variant is declared by the same rules as a top-level
declaration:

| After the variant name | What it is | Example |
|---|---|---|
| `( ... )` | positional variant | `Some(T)`, `Ok(T)`, `Point(f64, f64)` |
| `{ ... }` | record variant | `Circle { radius f64 }` |
| nothing | unit variant | `None`, `Red`, `Origin` |

```nova
type Option[T] enum
    | Some(T)                 // позиционный — несёт значение T
    | None                    // unit — без полей, само по себе значение

type Shape enum
    | Circle { radius f64 }   // record-вариант
    | Point(f64, f64)         // позиционный
    | Origin                  // unit
```

`None` is a value of type `Option[T]`, **not a function and not a constructor**.
Used without parentheses:

```nova
ro x = Some(42)              // позиционный — нужен аргумент
ro y = None                  // unit — без скобок
```

A record variant is built with the brace form, and the construction has the same
head as the pattern ([D54](decisions/03-syntax.md#d54), amendment 2026-10-01): the
bare variant name, or the name qualified by the sum's name:

```nova
ro c = Circle { radius: 1.0 }
ro d = Shape.Circle { radius: 1.0 }   // the same, with a qualified head
```

Details — [D17](decisions/02-types.md#d17).

### A temporary `consume` value in a view position (D476)

A temporary of a consume type landing in a view position — as an unqualified
argument, or as the receiver of a harmless method — used to be refused. It now
**expands into a consume scope**:

```nova
get_luck().print()
// desugars to:
consume t = get_luck() { t.print() }
```

The scope is **narrow**: it wraps the expression the temporary takes part in, not
the whole enclosing call, or the resource would be held for as long as a
neighbouring argument runs.

```nova
f(get_luck().id(), g())
// desugars to:
{
    ro arg1 = consume t = get_luck() { t.id() }
    ro arg2 = g()
    f(arg1, arg2)
}
```

The block is an EXPRESSION (D188), so no statement slot is needed — it works where
there is none:

```nova
while consume t = get_luck() { t.more() } { … }
```

A loop condition is re-evaluated on each iteration, so the scope is created and
cleaned on each iteration; the right operand of `&&` is evaluated conditionally,
so the scope is entered conditionally.

**What the rule does NOT do.** It leaves a consume PARAMETER alone (`f(make_tx())`
against `f(consume x Tx)` is already legal — ownership passes without a binding),
and it does not rescue a named binding of the wrong form: `ro opt = get_job()`
stays an error, the legal form being `consume opt = get_job()`. For a type with no
`@cleanup` (strictly linear) the expansion yields an unconsumed binding and
`D133-not-consumed` fires as it should.

**The price, stated out loud:** a cleanup may carry an effect, and then `Fail[E]`
must appear in the enclosing function's signature — a line that reads like a print
can demand one. In exchange, no diagnostic may ever name the synthetic binding: it
points at the expression the author wrote.

The norm is [D476](decisions/03-syntax.md); no compiler implements it yet.

### Recursive types — the `indirect` marker (D477)

A sum is placed **by value**, so a variant whose payload contains the type itself
would have an infinite size. Indirection is declared **explicitly**, by a marker on
the declaration:

```nova
type SqlType enum
    | TInt
    | indirect TList(SqlType)      // the variant's payload lives behind a pointer
```

The box is invisible at the use site: a `match` arm binds the inner value directly,
and no `unsafe` is required.

**Value placement is Carina's to implement** (plan 274, T2); the oracle has none
planned — the owner's criterion is to change the oracle only for what Carina
cannot build without, and a heap sum does not block her. **As of D477 sec 5b
(2026-09-25) the oracle PARSES the marker** — the token is accepted and
discarded, the sum stays on the heap as always — which unblocks code written
against the future syntax (plan 286) without granting placement:
`E_RECURSIVE_NEEDS_INDIRECT` and `E_RECURSIVE_NO_BASE_CASE` below are Carina's
only, too.

```nova
match t {
    SqlType.TList(inner) => …      // inner : SqlType
    _                    => …
}
```

**Where the marker sits is one rule applied to two shapes:** it goes on the unit
whose size is computed separately. A sum's size is the maximum over its variants,
so the marker goes on the **variant**; a `value`-record's size is the sum of its
fields, so it goes on the **field**:

```nova
type Job value {
    name str
    job indirect Option[Job]
}
```

**The marker answers "how much space", not "where does it stop".** A bare
`job indirect Job` with no `Option` has a finite size and is still unbuildable:
constructing a `Job` would require a finished `Job`. The base case comes from an
`Option` or from a leaf variant, and the compiler distinguishes the two refusals
(`E_RECURSIVE_NEEDS_INDIRECT` and `E_RECURSIVE_NO_BASE_CASE`) because they call for
different fixes.

**A plain record needs no marker:** a by-value reference to a heap type is
pointer-sized rather than object-sized, so `type Job { job Option[Job] }` is finite
without it. The obligation lands on exactly those who asked for by-value placement.

The norm is [D477](decisions/02-types.md); no compiler implements it yet.

## Creating values and pattern matching

```nova
type BigRec value { a i64  b i64  c i64  d i64 }   // 32 байта

type Node enum
    | Leaf
    | indirect Decorated(BigRec, Node)             // за указателем ОБА поля
```

```nova
ro p = Point(1.0, 2.0)
ro u = User { id: 1, name: "alice" }
ro c = Circle { radius: 5.0 }
ro s = Active

// доступ к полям (D37)
println(u.name)              // record — по имени
println(p.0, p.1)            // позиционная — по индексу
ro pair = (1, "alice")
println(pair.0, pair.1)      // кортеж — то же

// создание массивов (D38)
ro xs []int = []                          // пустой, тип из annotation
ro ys = []int.new()                       // через static-метод
mut buf = []u8.new(cap: 1024)             // pre-allocation, ровно 1024 слота (D372-amend2)

// turbofish для дженериков (D38)
ro n = parse[int]("42")?                  // явный T = int
ro m = HashMap[str, int].new()            // явные K, V

// Базой turbofish'а может быть только имя ТИПА (D38, амендмент 2026-09-18).
// Запись `base[X].method(...)` неоднозначна на вид: отличает формы лишь то,
// чем является база. Имя ЗНАЧЕНИЯ даёт индексацию с вызовом метода на ЭЛЕМЕНТЕ.
ro m2 = HashMap[str, int].new()           // база — ТИП    -> turbofish
ro len = rows[i].len()                    // база — ЗНАЧЕНИЕ -> rows[i], затем .len()

// Set[T] — множество, обёртка над HashMap[T, ()] (использует use-embed, D39)
mut s = Set[int].new()
s.insert(1)                               // -> bool, false если дубликат
s.contains(1)                             // -> bool

mut t = Set[int].new()
t.insert(2)
ro union = s | t                          // union/intersect/difference — через
ro inter = s & t                          // operator overloading (D46), не методы
ro diff  = s - t

match shape {
    Circle { radius }    => 3.14159 * radius * radius
    Square { side }      => side * side
    Triangle { a, b, c } => heron(a, b, c)
}

match result {
    Ok(value)  => value
    Err(error) => default
}
```

## Pattern matching

```nova
fn classify(x) => match x {
    0          => "zero"
    n if n >= 1 && n <= 9 => "digit"
    n if n < 0 => "negative"
    _          => "big"
}
```

Each arm has the form `pattern => result`, optionally with a **guard**
`pattern if condition => result`. The compiler tries arms top-down,
takes the first one where the pattern matched AND the guard is true.

**Kinds of patterns:**

| Form | Example | What it does |
|---|---|---|
| Literal | `0`, `"hello"`, `'a'`, `true` | comparison by value; the literal has the scrutinee's type, `char` and the integers do not mix (D486 §2, amendment 2026-10-01) |
| Name (binding) | `n`, `x` | catches any value, binds it to a name |
| Wildcard | `_` | catches any value, binds nothing |
| Constructor | `Some(v)`, `Ok(value)`, `None` | destructures a sum-type variant |
| Record | `User { id, name }` | destructures record fields |
| Tuple | `(a, b)`, `(_, value)` | destructures a tuple |
| Disjunction | `Red \| Yellow`, `Aa(n, s) \| Bb(s, n)` | matches when any alternative matches |
| Guard | `n if n < 0` | a pattern + an extra condition |

**The alternatives of `|` bind the same names, each of one type in every
alternative, and binding goes BY NAME** ([D486](decisions/03-syntax.md#d486),
amendment 2026-10-01): in `Aa(n, s) | Bb(s, n)` the name `n` is taken from where the
matching alternative bound it, not from its position in the first one. Different
name sets are `E_OR_PATTERN_BINDING_MISMATCH`; different types of one name are an
error too.

**A variant pattern names a variant of the scrutinee's type** ([D486](decisions/03-syntax.md#d486) §2,
amendment 2026-10-03): a variant of its sum, `Some`/`None` of `Option`, `Ok`/`Err` of `Result`,
a named tuple's own constructor. A variant of another sum -- in any arm, with `_` or without,
nested in a payload, and in `if Pat = expr` -- is `E_MATCH_FOREIGN_VARIANT`.

**A pattern's literal has the scrutinee's type** ([D486](decisions/03-syntax.md#d486)
§2, amendment 2026-10-01): a string literal over a `str` (compared by content), a char
literal over a `char` (by codepoint), an integer literal over an integer type. `char`
and the integers do not mix (D128), as in an expression -- `97` over a `char` is a
type error:

```nova
fn kind(c char) -> int => match c {
    'a' => 1        // a char literal over a `char`: compared by codepoint
    '\n' => 2
    _ => 0          // `char`, like `str` and `int`, needs a catch-all
}
// `match c { 97 => 1  _ => 0 }` is refused: an integer literal over a `char`
```

**A bare name in a pattern ALWAYS binds, even when a constant has that name.**
`match w { MUT_W => 1, _ => 0 }` does not compare `w` against `MUT_W`, so the
form is refused (`E_MATCH_CONST_PATTERN`): a comparison is written as a guard --
`w if w == MUT_W => 1`. The list of pattern forms is CLOSED
([D19](decisions/03-syntax.md#d19), amendment 2026-09-18): a form absent from the
table above is not accepted.

**One pattern grammar for all five sites** ([D486](decisions/03-syntax.md#d486),
2026-09-28): a match arm, a `ro`/`mut`/`consume` binding, an `if` condition, a
`while` condition and a `for` header share one production; the sites differ only
by positional predicates: a binding and `for` are irrefutable (no literals,
variants, arrays, disjunctions), a condition has no literals, `_` or
disjunctions, and a bare name there needs `ro`/`mut` (D34). The predicate judges
the whole pattern at any depth: `ro (a, Some(b)) = p` and `if Some(3) = o` are
refused like their top-level forms; the one exception is `_` inside a condition
pattern, which is legal (`if Some(_) = o`) — only a pattern that is `_` as a whole
is meaningless. A word before a bare name in a condition is the binder's mode
(`if ro n = f() && n > 0`); before a constructor it is refused (`if mut Some(x)` →
`if Some(mut x)`). **`..` is the only
marker of a deliberate skip and is required for a partial destructuring in every
form and position** — record (`User { id, .. }`), tuple (`(a, ..)`, positional
only; a named tuple is destructured with the brace form `{ x, .. }`), array
(`[a, .., z]`); the implicit field skip, formerly legal in `match`, is retracted
(`E_RECORD_PATTERN_NEEDS_REST` in every position). `consume` on a binder inside a
pattern is allowed in conditions too (`if Some(consume x) = opt { … }`); only the
mode before the whole pattern is refused (`E_CONSUME_IN_CONDITION`; `ro`/`mut` before a
constructor or destructuring pattern — `E_OUTER_RO_IN_CONDITION` / `E_OUTER_MUT_IN_CONDITION`,
they stand only before a bare name: `if ro n = f()`). Any name in a
pattern may carry a type (`ro (a int, b) = pair`, `for (k str, v) in pairs`): the
type is only checked — never converted, never used as a filter (D486 amendment
2026-09-30).

**A `_`-prefixed name may not be used, and `_` may not discard a linear
value** ([D461](decisions/03-syntax.md#d461)). The prefix is a promise that the
value is not needed, and the compiler holds you to it -- for any type, not only
linear ones. And `_` binds nothing, so discarding a linear (`consume`) payload
with it would leak the resource without a single keyword: that is an error too.
Prefixes reserved for the compiler (`_nova_`, `_at_`, `__`) are exempt -- the
rule is about a human convention.

**A program does not declare a name in the compiler's namespaces**
([D487](decisions/03-syntax.md#d487)): no local, parameter, field, variant,
function, method, type, effect, protocol, constant, module value, generic
parameter or pattern binding may start with `_nv_`, `_nova_`, `_at_` or `__`
(`E_RESERVED_NAME`). The code generator writes its own names there in the
generated C, so a program name in the same space could collide with one of
them. Not judged: the name of an `extern "C" fn` (a C library's symbol),
references, and `_` / `_x` (D461 above).

```nova
ro _y = 7
_y * 2                       // error: `_y` is declared unused

match open() {
    Ok(_)  => ()             // error: a linear payload may not be discarded
    Err(_) => ()             // fine: `()` is not linear
}

match open() {
    Ok(consume r) => r.close()   // the one lawful spelling
    Err(_)        => ()
}
```

Where the grammar forces the transfer there is no decision to document, so the marker is not needed (D157, amendment 2026-09-24): a payload name used exactly once, as an arm's tail, a `return`, or a constructor argument — `Ok(s) => s`, `Ok(v) => Ok(v)`. Any other use, as `r.close()` above, still needs `consume`. Implementation: plan 293.

**Exhaustiveness check.** The compiler checks that the match covers all
possible cases. If not — an error naming the uncovered variant. This works
for sum types and bool. For general types (`int`, `str`) you need either a
`_`-wildcard or an explicit check of all considered values.
The error code is `E_MATCH_NON_EXHAUSTIVE`, one for sums, `bool` and open types (`int`, `str`, `char`, `f64`, tuples holding them); an empty `match` over an inhabited type is the same error (registry 221.1 #1415).

```nova
type Color enum Red | Green | Blue

fn name(c Color) -> str => match c {
    Red   => "red"
    Green => "green"
    // ОШИБКА: missing variant `Blue`
}
```

`match` is an **expression**, returns a value. All arms must have
a compatible type (or a common supertype, or wrapped in a sum type).

### Record literals and patterns

**Shorthand** — when the field name matches a variable name in scope:

```nova
ro key = "alice"
ro value = 42

ro entry = Entry { key, value }                 // shorthand обязателен (D52)
ro entry = Entry { key, value, extra: "data" }  // можно смешивать
// `Entry { key: key }` — ОШИБКА: используйте shorthand `{ key }`.
```

**Partial destructuring** — list only the needed fields, and then `..` is required:

```nova
match @buckets[idx] {
    Occupied { value, .. } => Some(value)        // key пропущен явно
    _                      => None
}
// Occupied { value } => … — ОШИБКА E_RECORD_PATTERN_NEEDS_REST:
// неявный пропуск полей ретрактирован (D486 §3), во всех позициях.
```

**Renaming on destructuring:**

```nova
Occupied { key: k, value }      // key переименовано в k, value совпадает
```

Details — [D17](decisions/02-types.md#d17).

### `for` / `while` / `loop` loops

```nova
for x in list { ... }            // x — immutable binding на каждой итерации
for mut x in list { ... }         // x можно мутировать в теле
for x int in nums { ... }         // явный тип элемента
for mut id u64 in ids { ... }     // mut + явный тип элемента
for (i, x) in list.iter().enumerate() { ... }   // индекс через iterator-адаптер

while cond { ... }                // условный цикл
loop { ... }                      // бесконечный, выход через break/return
ro a = loop { ... break v }       // loop — выражение: значение цикла (D485)
```

**An explicit element type — `for x TYPE in iter`** — is optional and
follows the universal "name type" rule (like `ro x int`, `fn(x int)`,
`[T Bound]`). The annotation is **checked by the compiler**: if `TYPE` does
not match the iterator's actual element type — a compile error. That makes it
a *checked assertion* (pins the expectation; a change of the source type →
a loud error), not a silent documenting sugar. Go/Rust/TS
do not give a loop-variable annotation at all — Nova has it as a strict,
checkable superset. The annotation only checks — it neither converts the value
nor filters elements.

**A `for` header is a pattern** ([D486](decisions/03-syntax.md#d486)): the same
grammar as a `ro`/`mut`/`consume` binding and the same rules — the position is
irrefutable, so a literal, a variant (`for Some(x) in …`), an array and a
disjunction are refused (`E_REFUTABLE_BINDING`), while a tuple and a record are
allowed (`for (k, v) in pairs`, `for { id, .. } in users`), and a partial
destructuring needs `..`. Any name of the pattern may carry a type:
`for (k str, v) in pairs`. The expression after `in` (a range `a..b` included) is
evaluated once, before the first iteration (D58).

A variable in `for x in iter` — an **immutable binding** (like `ro`, no
`mut`), receiving a **new value** on each iteration. It cannot be
reassigned in the block body:

```nova
for x in list {
    x = 5                         // ОШИБКА: x immutable
}

for mut x in list {
    x = transform(x)              // ок
}
```

This is consistent with the D32 + D33 rule — all bindings are immutable by
default, mutation explicitly via `mut`. There is no `const` or `final`
marker in Nova — immutability is already the default.

`break` / `continue` — standard, no labels; both are expressions of type `never`
(AMEND D25), and outside a loop they are an error. `break <value>` only in `loop`:
the value becomes the loop's value, and the type of `loop` is the common type of
all its `break`s ([D485](decisions/03-syntax.md#d485)).

### A pattern in a condition — `if pattern = …` / `while pattern = …`

A pattern match right in the condition — a short alternative to `match` for
a single variant:

```nova
// если в кеше есть — вернуть
if Some(data) = cache.get(key) {
    return data
}

// извлечение из Result
if Ok(user) = Db.find(id) {
    process(user)
} else {
    Log.warn("user not found")
}

// while с паттерном — итерация пока паттерн совпадает
while Some(line) = reader.read_line()? {
    process(line)
}

// guard-условие через && (Plan 106)
if Some(user) = lookup(id) && user.is_active {
    process(user)
}
```

> The guard condition works for `while` too: `while pattern = expr &&
> bool_guard { ... }`. ⚠ Several pattern conditions in one `if`
> (`if Some(x) = a && Some(y) = b`) are not yet implemented — one pattern
> plus a bool-guard.

Local bindings (`data`, `user`, `line`) are available **only in the block
body**. After the closing `}` — unavailable.

**`while` with a pattern** ([D486](decisions/03-syntax.md#d486) §1, amendment
2026-09-30): the condition expression is evaluated again before every iteration;
the names it binds live one iteration and are bound afresh each time; the loop
ends at the first mismatch; there is no `else` branch; the loop has no value —
`break <value>` inside it is `E_BREAK_VALUE_OUTSIDE_LOOP_EXPR` (only `loop` yields
a value, D485).

Details — [D34](decisions/03-syntax.md#d34), [D486](decisions/03-syntax.md#d486).

## Instance methods and static functions

Nova has **two kinds of functions associated with a type**, distinguishable
by the declaration syntax:

```nova
// конструктор / static — через точку, без @
fn Account.new(owner str) -> Account =>
    Account { _balance: 0, owner }

// метод инстанса — через пробел и @, неявный self
fn Account @balance() -> money => @_balance

fn Account @is_solvent() -> bool => @_balance > 0

// мутирующий метод — mut перед @name
fn Account mut @deposit(amount money) {
    @_balance += amount
}
```

**Usage:**

```nova
ro acc = Account.new("alice")    // вызов constructor через точку
acc.deposit(100)                   // вызов метода — точка + скобки
ro bal = acc.balance()            // getter, обязательные скобки
```

### `@field` for field access

Inside a method (`@method` or `mut @method`), self's fields are accessible
via **`@field`** — the only form:

```nova
fn Account @summary() -> str =>
    "${@owner}: ${@_balance}"      // = self.owner, self._balance
```

`@.field` is **invalid** — a dot is not used. `@field` — the only
correct form.

`@` without a field — the **value of the current instance**:

```nova
fn Account @copy() -> Account => @
fn Account @send_to(tx ChanWriter[Account]) => tx.send(@)
```

### Parentheses are mandatory for calls

```nova
acc.balance()              // вызов метода
// acc.@balance            // НЕвалидно — bound method value в Nova нет
Account.@balance           // unbound method value, тип: fn(Account) -> money
|| acc.balance()           // lambda (замена bound): тип fn() -> money
Account.new                // static-функция как значение, тип: fn(str) -> Account
```

The programmer and the LLM instantly distinguish: a call = with
parentheses, a value = without. No properties with side effects.

### Argument evaluation order in a call: left to right (D484)

Call arguments are evaluated **left to right, in source order**, and that order
is **observable**: if two arguments produce effects, the program must see them
in exactly that order.

```nova
f(say("left"), say("right"))   // left first, then right
```

The rule is not new. It lived inside D188, in the prose about the disarm point,
and was therefore unfindable -- three searches over a month walked past it. The
single word added here is *observable*, and it is not decoration: without it the
rule reads as a hint to the compiler, which it is free to ignore. The norm and
its price: [D484](decisions/03-syntax.md#d484).

**Operator operands follow the same rule** (D484 section 6, 2026-10-07): by D46,
`a + b` is `a.plus(b)`, that is `plus(a, b)` -- the operands are the arguments of
one call, so the left one is evaluated before the right one, observably, for every
type, built-in ones included. Compound assignment `a op= b`, `&&`/`||`/`??` (the
right side runs only if needed, never before the left) and the receiver of a method
call `x.m(...)` go the same way.

```nova
mark("p", 1) + mark("q", 2)   // "p" first, then "q"
```

### One internal form -- `@` as the receiver's type variable (D458)
The sugar above (`fn Type mut @job(a int) -> @`) is unchanged -- it stays
the only DECLARATION form for a method. D458 (2026-08-12, implementation --
plan [273](../docs/plans/273-one-form-for-methods-and-functions.md),
in progress) formalizes what `@` is inside the compiler and in a method
value's type: the receiver's type variable (an analogue of `Self`), bound by
the first parameter -- the same variable that already appears in `-> @` and
`Option[@]`. The consequence for values: `Account.@balance` is typed as
`fn(mut @Account) -> @`, not `fn(Account) -> money` -- the type carries `@`,
and such a type CANNOT be cast to a plain function type (`as fn(...)` is
forbidden both ways for this -- use a lambda instead). The compiler form
(`fn job(mut @Type, a int) -> @`) is forbidden as a DECLARATION in source
(`E_D458_COMPILER_FORM_IN_SOURCE`), but legal as a TYPE annotation:
`ro f fn(mut @Type, a int) -> @ = Type.@job`.

### Generics

```nova
fn HashMap[K, V].new() -> HashMap[K, V] => ...        // generic на типе
fn HashMap[K, V] @get(key K) -> Option[V] => ...      // тоже
fn[T] []T @map[U](f fn(T) -> U) -> []U => ...         // generic на методе [U]
```

Details — [D35](decisions/03-syntax.md#d35).

## Embed and delegation: `use Type` and `use name Type`

Composition instead of inheritance. `use` is a **field + auto-proxy of
methods**:

```nova
type Account {
    owner str
    balance money
}

fn Account mut @deposit(amount money) => @balance += amount

// embed: имя поля обязательно (D39 — alias всегда явный)
type AuditedAccount {
    use account Account
    audit_log []AuditEntry
}

fn AuditedAccount mut @withdraw(amount money) Fail[AuditError] {
    @account.deposit(-amount)               // явный вызов "родителя" через имя поля
    @audit_log.push(AuditEntry.new(amount))
}

ro aa = AuditedAccount { ... }
aa.deposit(100)                              // авто-прокси: account.deposit
aa.balance                                   // авто-прокси: account.balance
```

The field name is **mandatory** with `use` ([D39](decisions/02-types.md#d39))
— consistent with [D30](decisions/03-syntax.md#d30) (fields snake_case):

```nova
type Wrapper[K, V] {
    use w HashMapIter[K, V]      // имя поля = "w"
    extra int
}

fn Wrapper[K, V] @next() -> Option[Pair[K, V]] => @w.next()

// конфликт двух embed — псевдонимы обязательны
type Composite {
    use a TimerA
    use b TimerB                  // оба определяют tick() — нужны имена
}
```

**Override.** A method of the same name on the outer type shadows the proxy.
Access to the "parent" — via the field name:

```nova
fn AuditedAccount mut @deposit(amount money) {
    @account.deposit(amount)                // вызов оригинала через имя поля
    @audit_log.push(AuditEntry.new(amount))
}
```

**`use` is not inheritance.** `AuditedAccount` is not a subtype of `Account`.
Functions `fn(Account)` take `Account`, not `AuditedAccount`. Structural
interfaces are a separate mechanism (see below).

Details — [D39](decisions/02-types.md#d39).

## Parameter passing

Objects (record, sum-type, arrays) are passed **by reference** into the managed
heap. Primitives (`int`, `bool`, `f64`, ...) — **by value**.

The `mut` prefix allows mutation.

```nova
type Account { balance money }    // обычное поле — мутируется у mut binding'а

// без mut — иммутабельный view, мутация запрещена
fn show(acc Account) Io => println("${acc.balance}")

// с mut — мутации видны вызывающему
fn deposit(mut acc Account, amount money) {
    acc.balance += amount
}

mut my_acc = Account { balance: 100 }
deposit(my_acc, 50)
// my_acc.balance == 150  ← мутация видна

show(my_acc)
// показывает 150, my_acc не изменён
```

### Field kinds: `ro` for never-mut, `mut` for cache

```nova
p.read()        // операция НАД указателем (примитив)
p*.field        // поле ЦЕЛИ
p*.method()     // метод ЦЕЛИ
```

```nova
p*.field        // p : *T
p**.field       // p : **T
```

```nova
fn edit[T](mut x T) -> ref mut T => x  // сквозь неё пишут: mut-параметр — место вызывающего
fn ptr_read[T](p *T) -> ref T          // сквозь неё читают: место адресует указатель

```

**Linearity through a pointer** ([D216 amendment 2026-09-25](decisions/02-types.md#d216-typed-pointer-family--unsafe-model--null-safety-через-npo)):
`p.write(v)` / `p.write_at(i, v)` and `p.read()` / `p.read_at(i)` copy, for an ordinary `T` only;
`p.write_consume(v)` / `p.write_consume_at(i, v)` moves ownership into memory, for any `T`;
`p.read_consume()` / `p.read_consume_at(i)` is a move out with an owned result; to look without
taking the value out, `p.view(f)` / `p.view_at(i, f)` lends the element to a closure as a view
parameter. The rules are the same in safe and unsafe code.

**What `mut` on a parameter means** (D326 Р3, amendment 2026-09-24): the right to change the value RECEIVED, not a link to the caller's variable. For a value type the value is the caller's storage — assigning it is visible outside. For a heap type the value is the object: changing the object is visible, while assigning the parameter only rebinds the local name, and the compiler warns `W_MUT_HEAP_PARAM_REBIND`. Heap-ness is a property of the REPRESENTATION (amendment 2026-10-03): a record without `value`, a newtype over a heap type and a function value `fn(..) -> ..` are heap types — a temporary of one is a legal `mut` argument; primitives, `value` records, sums and tuples are value types.

```nova
type Account {
    ro id u64                // никогда не меняется (D36)
    ro owner str             // тоже
    balance money                  // мутируется у mut-binding
    closed bool                    // тоже
    mut last_cached_total money    // мутируется ВСЕГДА (для cache/lazy)
}

// group-syntax — несколько полей одного типа через запятую
type Point { x, y, z f64 }
type Color { r, g, b u8 }
```

Details about field mutation rules — [D36](decisions/02-types.md#d36).

| Form | Passing | External mutation |
|---|---|---|
| `x int` | by value | no |
| `o Order` | managed reference | no (immutable) |
| `mut o Order` | managed reference | yes |

For perf-critical code the compiler uses **escape analysis**:
non-escaping values stay on the stack, without managed-heap allocations.
The programmer writes nothing special. For real-time — the attribute
`#realtime nogc` on a function ([D172 §7](decisions/06-concurrency.md#d172-realtimeblocking-sync-class-annotation-system-plan-1036);
historically [D64](decisions/04-effects.md#d64)); no block form. Arena
allocations via `region { }` — a
designed form ([D6](decisions/05-memory.md#d6)),
⚠ not implemented in the current compiler.

Details — [D32](decisions/02-types.md#d32).

## Optional parameters — via record + spread, not defaults

Functions in Nova have **no default parameter values** (deliberately — see
[history/rejected.md](decisions/history/rejected.md)). When a function has
many parameters with reasonable defaults, the **options-record + spread**
pattern is used: a combination of a record type with a default constant
([D52](decisions/02-types.md#d52)), record-coercion in a position with a
known type ([D55](decisions/02-types.md#d55)) and spread `...obj`
to override individual fields ([D60](decisions/03-syntax.md#d60)).

```nova
type ServerOpts {
    port     int
    host     str
    max_conn int
    timeout  Duration
}

const SERVER_DEFAULTS ServerOpts = {
    port:     8080,
    host:     "0.0.0.0",
    max_conn: 1024,
    timeout:  30.seconds(),
}

fn serve(opts ServerOpts) Net -> () => ...

// Все дефолты:
serve({ ...SERVER_DEFAULTS })

// Override одного-двух полей:
serve({ ...SERVER_DEFAULTS, port: 9000 })
serve({ ...SERVER_DEFAULTS, port: 9000, max_conn: 4096 })

// Совсем кастом:
serve({ port: 9000, host: "127.0.0.1", max_conn: 16, timeout: 5.seconds() })
```

**Advantages over default values:**

1. **All options are visible at the call site** — the programmer and the
   LLM do not guess what "the rest of the defaults" means. `...SERVER_DEFAULTS`
   explicitly says "take everything else from there".
2. **Defaults are reused** — `SERVER_DEFAULTS`, `TEST_DEFAULTS`,
   `DEV_DEFAULTS` for different environments.
3. **Refactoring is safe** — added a field to the record, spread calls
   pick up the new field; calls without spread — a compile error "missing
   field", the programmer sees every place.
4. **Composition** — several spreads: `{ ...BASE, ...OVERRIDES, port: 9000 }`.
5. **No new grammar** — works via existing D52 + D55 + D60.

**When such a pattern is redundant:**

- A function has **2–3 parameters** without defaults — written directly:
  `fn move(x int, y int)`.
- The defaults are semantically different ("modes") — better separate
  functions or a sum-type: `fn parse_strict(s str)`, `fn parse_lenient(s str)`.

Details: [D52 record](decisions/02-types.md#d52),
[D55 coercion](decisions/02-types.md#d55),
[D60 spread](decisions/03-syntax.md#d60).

## Effects in the signature

Any interaction with the outside world is an effect, declared between `)` and `->`:

```nova
fn double(x int) -> int                          // чистая
fn parse(s str) Fail -> int                    // может бросить
fn save(u User) Fail Db Log -> ()              // три эффекта
fn fetch(url str) Net Fail -> Response          // сеть + ошибки (async — ambient, не пишется)
```

**`?` and `!!`** — two postfix operators for `Option`/`Result`
([D85](decisions/04-effects.md#d85)):

- `expr?` — an early return of the wrapper (needs `-> Option/Result`).
- `expr!!` — throw via `Fail[E]` (needs `Fail[E]` in the signature).

```nova
// throw-стиль через !!
fn pipeline(s str) Fail[ParseError] -> int {
    ro n = parse(s)!!
    ro doubled = n * 2
    validate(doubled)!!
    doubled
}

// return-стиль через ?
fn pipeline_r(s str) -> Result[int, ParseError] {
    ro n = parse(s)?
    ro doubled = n * 2
    validate(doubled)?
    Ok(doubled)
}
```

Details — [effects.md](effects.md), [revolutionary.md](revolutionary.md).

## Contracts (optional)

```nova
fn withdraw(mut acc Account, amount money) Fail -> ()
    requires amount > 0
    requires acc.balance >= amount
    ensures acc.balance == old(acc.balance) - amount
=>
    acc.balance -= amount
```

Without contracts the code works as usual. With them the compiler tries
to prove statically; what it cannot — turns into a runtime check in
debug mode.

## Handlers — literals for `protocol`-effects

```nova
type Logger effect {
    log(msg str) -> ()
}

fn process(x int) Logger -> int {
    Logger.log("processing ${x}")
    x * 2
}

// handler — обычное значение через keyword `effect` (D61)
ro console = effect Logger {
    log(msg) => println("[LOG] ${msg}")
}

// применение через with
fn main() Io -> () {
    with Logger = console {
        process(42)
    }
}
```

`return value` or the final expression in a handler-method continues
the computation with the returned value. For an early exit from the whole
with-block — `interrupt v` (D61). `resume` does not exist in Nova.

## The effect name in code — three positions

```nova
fn process() Db -> ()                // 1. позиция типа
Db.query(sql`...`)                   // 2. операция активного handler'а
ro captured = Db                    // 3. сам активный handler как значение
```

The parser distinguishes by position.

## With-block — several substitutions in one

```nova
test "complex flow" {
    with Logger = collect_into(buf),
         Db = in_memory,
         Time = fixed(t0) {
        process_order(o)
    }
    assert(buf.contains("processed"))
}
```

After `with` — a comma-separated list of "effect = handler-expression",
then **one** body block.

## Concurrency — without `async/await`

```nova
fn fetch_all(ids []u64) Net Fail -> []User =>
    parallel for id in ids {
        fetch_user(id)
    }
```

Suspension in Nova is ambient runtime infrastructure, not an effect and not a
special construct (D62). The return type is `[]User`, not
`Future<[]User>`. Details — [revolutionary.md R7](revolutionary.md).

`parallel for` — structured concurrency: waits for all, cancels the tail
on error.

## Capability mode

```nova
fn run_user_script(code str) Fail -> Result =>
    forbid Net, Fs, Db {
        eval(code)
    }
```

Inside `forbid` the compiler will not let a call to a function with forbidden
effects through. A sandbox in types, not in the runtime.

## Performance — escape analysis and regions

The programmer writes ordinary code:

```nova
fn hot_loop(data []f64) -> f64 =>
    data.iter().sum()  // SIMD-авто, zero-alloc через escape analysis
```

The compiler decides itself: primitives — in registers, non-escaping
objects — on the stack, everything else — in the managed heap. No manual
references.

For a real-time hot path — the attribute `#realtime nogc` on a function
([D172 §7](decisions/06-concurrency.md#d172-realtimeblocking-sync-class-annotation-system-plan-1036);
historically [D64](decisions/04-effects.md#d64)); no block form. In the body of such a
function suspend operations and managed-heap allocations are forbidden.
Arena allocations via `region { ... }` — a designed form
([D6](decisions/05-memory.md#d6)), ⚠ not implemented in the current
compiler.

## Structural "interfaces" — `protocol`

No `interface`/`trait`. A structural contract — a separate keyword
**`protocol`**:

```nova
// именованный
type Printable protocol {
    @show() -> str
}

fn log_one(x Printable) Log -> () => Log.info(x.show())

// или прямо в сигнатуре, без имени — анонимный структурный тип
fn log_one(x { show() -> str }) Log -> () => Log.info(x.show())
```

Compatibility is **automatic by structure** — any type with suitable methods
automatically satisfies the protocol, no `impl`-blocks needed. `Self` is
valid in any type-context (protocol-block, effect-block, instance-method,
static-method, sum-variant) per [D66](decisions/02-types.md#d66):

```nova
type Hash protocol {
    @hash() -> u64
}

type Next[T] protocol {
    mut @next() -> Option[T]
}
```

`type` — for **data** (record, sum-type, alias). `protocol` — for
**behavior** (methods as a contract). Details — [D42](decisions/02-types.md#d42),
[D9](decisions/01-philosophy.md#d9) / [D15](decisions/02-types.md#d15).

## Generics

```nova
fn map[T, U](xs []T, f T -> U) -> []U =>
    [f(x) for x in xs]

// дженерик по эффектам — функция наследует эффекты `f`
fn map_eff[T, U, E](xs []T, f (T) E -> U) E -> []U =>
    [f(x) for x in xs]
```

Type parameters — after the name in square brackets `Name[T]`, not `<T>`.
Details — [D16](decisions/03-syntax.md#d16).
Arrays — `[]T` (dynamic), `[N]T` (fixed), [D27](decisions/03-syntax.md#d27).

## Generic bounds — `[T Protocol]` or `[T TypeSet]`

A type parameter is bounded via the unified "name type" rule (no colon) —
two ways: **protocol** (structural, any type with suitable methods) or
**type-set** (D310, below — a closed list of concrete types, a membership
predicate, not structural):

```nova
fn dedup[T Hash](xs []T) -> []T => ...
fn map[K Hash, V](m HashMap[K, V]) -> ...
fn fold[T, Acc](xs Iter[T], init Acc, f fn(Acc, T) -> Acc) -> Acc
```

A bound is a **protocol-type** ([D53](decisions/02-types.md#d53)). The same
`Hash` stands both in a value type position (existential) and in a bound
(universal via monomorphization):

```nova
fn dump(x Hash) -> u64 => x.hash()        // existential, dynamic dispatch
fn dump2[T Hash](x T) -> u64 => x.hash()  // universal, mono dispatch
```

**Parameter order — left to right.** A name in a bound must be
declared earlier:

```nova
fn get[K, V, C Index[K, V]](c C, k K) -> V => c[k]   // ok: K, V объявлены первыми
fn get[C Index[K, V], K, V](c C, k K) -> V           // ОШИБКА: K, V используются до объявления
```

**Multiple bounds** — via an anonymous protocol:

```nova
fn min[T protocol { @compare(other Self) -> int, @equal(other Self) -> bool }](xs []T) -> T
```

If the pattern repeats — extracted into a named protocol (`type Ord
protocol { ... }`).

**A bound in overload selection is a filter, not a ranking** ([D464](decisions/10-overloading.md#d464--бáунд-как-фильтр-отбора-отсев-без-ранжирования-2026-08-16)). A candidate whose bound does not hold on the inferred substitution drops out; a single survivor is taken silently; more than one survivor without structural dominance (concrete over generic, D84) is an ambiguity error — "whose bound is narrower" is never compared; no survivor is a bound error (D72). Checked in the checker from the bound itself, before monomorphisation; codegen receives a settled decision. The one exception is the linearity axis (amendment 2026-09-25): for a `[T]` / `[T consume]` pair an ordinary `T` takes `[T]` -- two values, a total order, no protocols compared; linearity decides after the mode axis and only between forms equal in everything else, and in a generic caller the form is chosen by the caller's bound, in the checker.

### Type-set — a bound by membership, not by structure

**Type-set** — the fourth kind-form of `type` (along with newtype/alias/
record-tuple/`enum`, D310): a named set of **concrete** types listed
explicitly. Unlike a protocol (any type with suitable methods satisfies
structurally), a type-set is a closed list — only the explicitly listed
members pass:

```nova
// inline — | разделяет члены, перед первым не нужен
type Num set int | f64

// многострочный — | обязателен у каждого члена, включая первый
type AnyNumber set
    | i8 | i16 | i32 | i64 | int
    | u8 | u16 | u32 | u64 | uint

fn[T Num] sum_two(a T, b T) -> T => a + b
```

Dispatch by the first token after `type Name` (like `enum`/`alias`) — `set`
is contextual, not a global keyword. A bound from a type-set behaves like a
protocol-bound: `[T Num]`. Composition with protocols — via `+`: `[T
SignedInts + Hash]` (T ∈ set AND implements Hash). **No more than one
type-set** in the bounds list (`E_MULTIPLE_TYPE_SETS`) — protocols
are allowed in any amount.

**Members — only concrete types**, listed by identity:
a newtype `type MyI8 i8` does not enter `{i8}` automatically — an explicit
listing is needed (`E_TYPE_SET_MEMBER_NOT_CONCRETE` for a protocol or an effect
as a member). **A member may itself be another type-set** (`type Ints set
SignedInts | UnsignedInts`): on the declaration of the outer set the members of
the nested one are flattened into its list, recursively and with deduplication
(`set Ints | i32` does not duplicate `i32`); a cycle (`type A set B`, `type B set
A`, or a direct self-reference) has no finite expansion — `E_TYPE_SET_CYCLE`.
**Mixing signed and unsigned integers in one set is allowed**, partially
(`set i32 | u32`) as well as fully — the former prohibition on a partial mix is
lifted (D310 amendment, Plan p424). The ready-made `SignedInts`/`UnsignedInts` in
the prelude (`std/prelude/protocols.nv`) stay useful where homogeneity of sign is
needed by substance, they are simply no longer the obligatory way to have it;
`Ints` is their full union and `Floats` is `f32 | f64` (added 2026-09-04). Four
sets in all. A `~` (repr/structural) bound is not accepted by a type-set.
Details — [D72](decisions/02-types.md#d72), [D310](decisions/02-types.md#d310-type-set-bounds-plan-1723).

## Conversions: `as` and `T.from(v)`

Two conversion ways for different scenarios. `from` — the name-convention
of a conversion-constructor (not a protocol-bound); a universal `v.into()`
(Rust-style, target type from context) does not exist in Nova:

```nova
// 1. as — compile-time, тривиальные cast'ы (D54)
ro n = 100 as u32                          // numeric
ro u = 42 as UserId                         // newtype ↔ underlying
ro code = NotFound as int                   // sum → int

// 2. T.from(v) — конвенция конструктора-конверсии, нетривиальная
//    конверсия с runtime-логикой (D73)
type Celsius f64
type Fahrenheit f64

fn Fahrenheit.from(c Celsius) -> Self =>
    Self((c as f64) * 9.0 / 5.0 + 32.0)

ro f1 = Fahrenheit.from(Celsius(100.0))    // static, единственная форма вызова

// Конверсия в строку — частный случай, тот же `from`:
ro s = str.from(42)                         // "42"
ro msg = "id=${user_id}"                    // sugar над str.from(user_id) —
                                              // для пользовательских типов
                                              // через Display/@display
```

**Which form when:**

- **`T.from(v)`** — the target type at the start, reads "build a Fahrenheit
  from this Celsius". The only call form of a conversion — a parallel
  instance form (`v.into()`) does not exist.
- For method-chains — specific named methods `to_X()`/`into_X()`
  (see "Contract conventions" above), not a generic conversion by the
  target type.

**The `as` vs `T.from` boundary:**

- `as` — bit/tag-level, without runtime code: `100 as u32`, `id as u64`.
- `T.from` — arithmetic, parsing, validation: `Fahrenheit.from(c)`,
  `User.from(json)`.

**The D73 vs D55 boundary:** D55 — automatic coercion in a position with a
known type: for record literals (`ro u User = { id: 1, name: "x" }`) and for
the value of any expression the sum-wrap rule accepts (a literal, a variable,
a call, a field read — clarified 2026-10-01).
`T.from(v)` — an explicit method call for arbitrary types.

**Where sum-lift stops (clarified 2026-08-04).** Auto-wrapping into the single
matching unary variant works for concrete types and for a
**generic-instantiated** named payload (`Node[K,V] enum Empty | Leaf(Wrap[K,V])`).
It does NOT work when the payload is a **bare type parameter of the sum itself**
(`Wrapper[T] enum W(T) | Empty`): the payload's kind is not matched against the
value's kind without substituting `T`, and no such substitution exists yet.
Details and status — in the [D55 amendment](decisions/02-types.md#d55).

Details: [D54](decisions/03-syntax.md#d54), [D73](decisions/08-runtime.md#d73).

## spawn / supervised / parallel for / detach

See [D14](decisions/06-concurrency.md#d14), [D50](decisions/06-concurrency.md#d50),
[D71](decisions/06-concurrency.md#d71).

### `spawn expr`

`spawn` is a keyword construct (not a function). Per the D50 spec — allowed
only inside a structured-scope (`supervised`, incl. `supervised(cancel:)`,
`parallel for`, `select`; and the stdlib `race`/`with_timeout` inside their
bodies); outside a scope — a compile error.

Inside a scope `spawn` puts a fiber into a queue and returns unit; the
result of the work — via captured `mut`-variables or channels. `spawn() { body }`
with empty parentheses is **forbidden** (no point; `spawn` is not a function).

```nova
supervised {
    spawn fetch_users()           // spawn + вызов функции
    spawn { compute(x) }          // spawn + inline-блок
}
```

#### Result type

**`spawn body` returns unit, always** (D50 + D71).
The body's result is not available to the caller. To get a value from a
concurrent execution:

```nova
// (1) прямой вызов — async прозрачный, suspension сама
ro users = fetch_users()

// (2) гомогенный fan-out — массив результатов
ro responses = parallel for url in urls { fetch(url) }

// (3) гетерогенная параллельность — mut-захваты
mut a = 0; mut b = 0
supervised {
    spawn { a = compute_a() }
    spawn { b = compute_b() }
}
```

**`spawn` outside a scope = compile error**: a bare `spawn` outside a
structured-scope does not compile. (Additionally: `spawn` always
returns unit, so `ro r = spawn { ... }` is pointless.)

### `supervised { body }`

A structured-concurrency scope. All `spawn`s inside wait for scope-exit before
launch; the scheduler resumes them in round-robin until all finish. See
D71 for the bootstrap semantics.

**Value-expression (Plan 173.1 Ф.1; D414 §4).** Returns its
trailing-expression, evaluated **after joining all children** (post-join —
children's mutations are visible). The void form (no trailing) — unit. The old
bootstrap stub "returns unit, trailing discarded" is lifted.

```nova
supervised {
    spawn handle_requests()
    spawn periodic_cleanup()
}                                  // ← ждёт пока обе fiber'ы не завершатся; unit

mut hits = 0
ro total = supervised {
    spawn { hits += fetch_a() }
    spawn { hits += fetch_b() }
    hits                           // ← значение ПОСЛЕ завершения всех детей
}
```

`Time.sleep(0)` inside the `supervised` body (at the main level) yields the
main-flow to queued fibers — one full pass of the scheduler queue.

### `parallel for x in iter { body }`

A fan-out parallel map: for each element of `iter` a fiber with `body` is
launched, results are collected into an array **in completion order
(Plan 173.1 Ф.2 / D414 §4 — dense, no holes; iteration order NOT
guaranteed; need order — `xs.sort()`)**. The return type — `[]T`, where `T`
is the `body` type (ANY type: primitive, record, value-record, tuple, sum,
nested `[]T`), the iterator — any (Iter-protocol, without `len()`). Collection —
via an internal channel (Sender-clone at spawn → send from the child → close at
exit; a drain-fiber inside the scope; a buffer `K = min(len, 16)` back-pressure).
Desugars into a supervised-scope with channel-drain.
The loop variable is captured **by value** (a snapshot at the moment of spawn).

```nova
// Семантически: параллельный map.
ro responses []Response = parallel for url in urls { fetch(url) }

// Или с inferred return type:
fn fetch_all(urls []str) Net Fail -> []Response =>
    parallel for url in urls {
        fetch(url)
    }
```

**Do not confuse with an ordinary `for`!** `for x in iter { body }` is a
**statement** (type `unit`), a body for side-effects:

```nova
for url in urls {
    Log.info(url)         // только side effect, ничего не возвращается
}
```

For a **sequential map** (collect a result array sequentially) —
use `.map()`, not `for`:

```nova
ro names []str = users.map(|u| u.name)
ro names []str = users.map() fn(u) => u.name      // trailing-fn
```

Summary:

| Form | Type | Semantics |
|---|---|---|
| `for x in iter { body }` | `unit` | statement, side-effects |
| `iter.map(\|x\| body)` | `[]T` | sequential map |
| `parallel for x in iter { body }` (body has trailing) | `[]T` | parallel map (fan-out) |
| `parallel for x in iter { body }` (no trailing) | `unit` | parallel side-effect loop |

⚠ Bootstrap limitation: array-mode works for T ∈ {int, bool,
f64, str} and iterators `a..b`, `a..=b`, array literal. Without a trailing —
the old semantics (statement, unit). See D71 in decisions/06-concurrency.md.

### `detach { body }`

Fire-and-forget: the body is pushed onto an orphan-fiber (a global supervisor,
not a local scope) and runs asynchronously — the caller returns
immediately, the body outlives the calling function. Requires the `Detach`
effect in the signature (D50; otherwise `[E_DETACH_REQUIRES_EFFECT]`).
Without a declaration `detach` is legal in a `test`-block body (effect-root)
and under an ambient-handler `with Detach = …` (mocking in tests).

An error/panic in a detached body — **LogAndDrop**: a log to stderr, the fiber
dies cleanly, the process and the other fibers continue (an orphan has no
call-site — nobody to return a `Result` to).

```nova
fn handle_request(req Request) Net Db Detach -> Response {
    ro resp = process(req)
    detach { write_audit(req, resp) }
    resp
}
```

### `supervised(cancel: tok) { body }`

Structured cancellation with an external token. An ordinary `supervised`-scope
with a named argument `cancel:` ([D102](decisions/03-syntax.md#d102-именованные-аргументы-и-значения-параметров-по-умолчанию)).
`tok` — a **caller-owned** value of type `CancelToken`: created by the calling
code, outlives the scope, can be captured/passed.
`tok.cancel()` from outside brings down all the scope's fibers — at the next
yield-point they throw `"scope cancelled"`.

```nova
ro tok = CancelToken.new()
supervised(cancel: tok) {
    spawn { do_thing() }
    spawn { do_other() }
}

// внешний kill-switch:
ro tok = CancelToken.new()
spawn { Time.sleep(5_000); tok.cancel() }
fetch_with_kill(urls, tok)
```

Token capabilities: `tok.cancel()`, `tok.is_cancelled()`,
`tok.bind(other)` for cascade cancellation. One token — one live scope
(bind-check). Details — [D75](decisions/06-concurrency.md#d75-supervisedcancel-tok--структурная-отмена-с-внешним-токеном).

### `Channel[T]` and `select`

Coordination between fibers via message-passing. `Channel[T]` — a
typed bounded channel with blocking semantics. **The only safe way** to share
data between fibers in the production-runtime
(an alternative — a shared `mut` — is UB under preemption).

```nova
ro (tx, rx) = Channel[T].new(10)     // -> (ChanWriter[T], ChanReader[T]); cap 10 (0 = unbuffered)
tx.send(value)                       // ЗАБИРАЕТ владение `value` (consume, D79/D91-амендмент);
                                      // блокирует если буфер полон; -> bool (false = закрыт)
ro v = rx.recv()                     // Option[T]; None = closed + drained
tx.close()                            // idempotent

// drain pattern:
while Some(msg) = rx.recv() {
    process(msg)
}
```

`send`/`try_send` **take ownership** of the sent value — after
`tx.send(value)` the variable `value` is unavailable (usage = a compile
error, the existing linearity check D131). Reason: the channel does not copy or
isolate the buffer — a shared pointer to the heap without ownership transfer
would be a data race under M:N by construction (two fibers on different
OS-threads mutating one object). Deliberate sharing of access to the channel
(not the value!) — via `tx.share()` (an extra writer-handle to the same
buffer, D91), not via reuse of an already-sent value.

`select { ... }` — multiplexing recv operations with an optional
`timeout` case:

```nova
select {
    Some(msg) = rx_a => process_a(msg)
    Some(msg) = rx_b => process_b(msg)
    Some(_) = ChanReader.close_after(Duration.from_secs(5)) => default_action()
}
```

If several arms are ready at once — the choice is pseudo-random
(Fisher-Yates shuffle, D94). A select-arm is an Option-pattern on a reader:
`Some(v) = rx => …` (ready on a value) / `None = rx => …` (ready on a
closed channel). There is no separate `<-` operator.

The full semantics (closed-channel, owner-actor pattern, rejection of
Mutex/Atomic) — [D79](decisions/06-concurrency.md#d79); `select` —
[D94](decisions/06-concurrency.md#d94).

### `Time.sleep(ms)`

A yield-point. Per D62 — an ordinary function, callable from anywhere (Async ambient).
Semantics: blocks the current fiber for no less than `ms` milliseconds.

**Implementation (Plan 22 Ф.4):** under the hood — a libuv `uv_timer_t`. The fiber
is parked via the park/wake API ([D93](decisions/06-concurrency.md#d93))
until the timer-callback fires. The scheduler meanwhile resumes other
fibers or goes into `uv_run UV_RUN_ONCE` (kernel-wait, CPU idle).

| Context | Implementation |
|---|---|
| Inside a fiber-body (spawn) inside supervised | park-on-`uv_timer_t` (D93) — CPU idle, real time |
| Outside a fiber, inside the `supervised` body | drain the queue until the deadline passes (Plan 22 Ф.5 → libuv-driven main) |
| Completely outside a scope | native OS sleep (Plan 22 Ф.5 → implicit main-scope, libuv) |

Cancel ([D75](decisions/06-concurrency.md#d75-supervisedcancel-tok--структурная-отмена-с-внешним-токеном)) interrupts a sleep
**immediately** via a generic `stop_cb` mechanism (D93): a cancel-token
closes the timer and wakes the parked fiber, which throws `"scope
cancelled"`. No need to wait for the timer to fire.

`Time.sleep(0)` — a fast yield (one scheduler pass, ~µs).

## Testing without mocks

`test "name" { body }` — a top-level test block. The name — a string
literal (any characters, usually a human description of behavior).
The body — an ordinary block of expressions; `assert(cond)` — a prelude function
([D26](decisions/08-runtime.md#d26)), necessarily with parentheses like any
fn-call.

```nova
test "withdraw decreases balance" {
    with Db = in_memory_db([acc1, acc2]) {
        ro acc = Account.new("alice")
        acc.deposit(100)?
        acc.withdraw(30)?
        assert(acc.balance == 70)
    }
}

test "insert and get" {
    mut m = HashMap[str, int].new()
    m.insert("a", 1)
    assert(m.get("a") == Some(1))
    assert(m.get("b") == None)
}
```

Tests are collected and run only under `nova test`. In an ordinary build
the body is skipped — no `#[cfg(test)]` wrappers. Effects are substituted
with the same `with`-blocks as in production, no mock framework.

## Panic — not an effect; the fiber dies, the PARENT observes

Division by zero, array out of bounds, overflow — these are
**not an effect**, it is `Panic`: no `Fail[DivByZero]` in signatures, no
`try/catch` around your own code. A panic kills the **current fiber** —
inside that fiber nothing can intercept it:

```nova
fn mean(xs []int) -> int =>
    xs.sum() / xs.len()                  // никакого Fail[DivByZero]

fn handle(r Request) Db Log -> Response =>
    process(r)             // если panic — fiber умирает, runtime вернёт 500
```

But a child fiber's death is **observable by its parent** — this is the
designed door, not a runtime internality
([D416](decisions/06-concurrency.md#d416), the `Supervisor` effect):
a `supervised` scope by default re-throws the first failed child's error at
the scope end, and under `with Supervisor = policy` the parent inspects each
failure (`on_child_fail(idx int, err any) -> Decision`) and decides
`Stop`/`Escalate` per child — built-in policies live in
`std/concurrency/supervisor`. So the precise rule is: *the failing fiber
cannot catch its own panic; the parent supervises it.* (An earlier revision
of this page said "the programmer does not catch panics in code" without the
supervisor half — corrected 2026-08-14 to match D416.)

`panic` is the death of a **fiber**, not the process. In a server only the
current request falls, everything else works. If you need to kill the
process for sure — a separate function `exit(code int, msg str) -> never`
([D13](decisions/08-runtime.md#d13)).

Details — [revolutionary.md R11](revolutionary.md), [D13](decisions/08-runtime.md#d13).

## Collection literals: `#from_pairs` and `#from_fields`

A map literal `[k: v, ...]` and a record literal `{field: val}` can turn into a
user type if that type is marked `#from_pairs` or `#from_fields`.

The only thing the type has to provide is **one static constructor** with an
optional capacity:

```nova
export fn T[K, V].new(cap int = 16) -> Self
```

Desugaring calls it as `T.new(cap: <number of elements in the literal>)` and
then fills the value with inserts. **Only** the constructor is required: the
former requirements `mut @cap(n)` and `insert_new` are dropped. If the type does
have `insert_new`, desugaring uses it as an optimisation (the method may be
private); otherwise it falls back to the ordinary `@insert`.

If a type carries the mark but has no constructor, that is a **compile error**
naming what is missing — not a silently ignored mark.

Normative text — [D450](decisions/02-types.md).
