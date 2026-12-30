# Functions and closures

> The English and Russian editions carry equal authority.

A `MainThread` function requires its caller to run on the main thread. A `#thread(pool)` function sends work to the blocking pool. Its caller waits for the result.

[Specification contents](nova-spec.md)

Follow a call from its arguments to its result. For access to the caller’s data, see [Ownership and borrowing](ownership.md).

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
passed after the call parentheses, it exits that block.

> **Nova Oracle limitation.** A block containing only `return` with a value can fail
> during C compilation.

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
D132 · D181 · D409 · [D326](decisions/02-types.md#current-d326)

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

> **Nova Oracle limitation.** The compiler can miss a missing type context or an
> incompatible second call. Calling closures extracted from a returned tuple may
> fail at link time.

Free names resolve when the closure is created. Parameters of one
closure are outside the scope of its siblings. Closures capturing the
same mutable binding share updates, even after the creating function
returns. Another invocation creates a separate binding. Redeclaring
the name leaves an earlier capture attached to its original binding.
A `return` inside a closure block exits that closure.

Capturing a value-type `mut` parameter requires a stable caller
location. A capture that can outlive that location requires automatic
lifetime extension of the location. The compiler rejects captures
whose stability or lifetime cannot be established before C generation.
[D326](decisions/02-types.md#current-d326)

Under [D22](decisions/03-syntax.md#current-d22),
the effects of a short closure are inferred from its body. They must fit
the contextual signature and be available where the closure is created.
Availability follows the enclosing function's effects and active
`with` handlers.

A full closure declares its own effect row under
[D62](decisions/04-effects.md#current-d62). Omitting the effect position declares
an empty row. An undeclared direct effect is an error. An undeclared
transitive effect is an error with `--strict-effects`. A sequential call
does not require a transitive marker declaration. The compiler still
checks the owner required by `SameThread` (D493). In a function
value's type, a closed row sets the upper bound for ordinary effects
under [D448](decisions/04-effects.md#current-d448). At a fiber boundary,
D493 also requires proof of a compatible owner or explicit exclusions
of the relevant marker effects.

Calls to named private functions can carry inferred ordinary effects
through private wrappers. An exported caller must declare or handle
such effects in both checking modes (D28, D62).

A `#thread(new)` entry allows direct calls only. A function value cannot
represent it. Returning a resource preserves its owner (D493, D441).

A sequential wrapper need not declare `Exclusive`. The compiler tracks the
resources used by its calls through callbacks and handlers at the point
of invocation. See [resource access contracts](effects.md) (D493).
A call through a handler wrapper uses the requirements of the resolved
operation after the concrete handler argument is bound.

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

The program prints one line.

```text
42
```

### Items bodies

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

Oracle reads the attribute. The checked Carina does not: the form is
outside its subset.

## Function arguments after call parentheses

Under [D43](decisions/03-syntax.md#current-d43), a parameterless
block can follow the call parentheses, as in `run() { … }`. Start the
block on the same line as the closing parenthesis. Pass a full closure
as the final argument, for example `apply(20, fn(x int) -> int { x + 2 })`.
A trailing `fn` after the call remains accepted during migration for
both block and `=>` bodies.

[D527](decisions/03-syntax.md#current-d527) allows `ForEach(tasks) { |task| Card(task) }` as a final positional argument. The parenthesized argument list must be nonempty and entirely positional. In `make() { |x| x }` a parameterless block still returns a closure. A signature mismatch in the new form reports `E_TRAILING_CLOSURE_SIGNATURE`. To return a function from the block after a nonempty argument list, parenthesize it as in `make(2) { (|x| x + 1) }`.

D527 covers method calls such as `obj.run(2) { |x| x + 1 }` and selection of a unique overload. Tests separately reject a closure with the wrong arity for a method and a closure with an incompatible result in an overloaded call.

For one positional short closure with parameters, write
`people.filter{|p| p.active}.map{|p| p.name}`. Statements may precede the
result, as in `xs.map{|x| ro y = x + 1; y * 2}`. Start the opening brace
on the method name's line. Keep parentheses in control heads that reserve
the next block, free calls and calls with other arguments. The old spelling
remains accepted until the automatic migrator ships. In `make() { |x| x }`
the parameterless block returns a closure.

Under [D512](decisions/03-syntax.md#current-d512), a function whose only
parameter is `fn() -> T` can drop the call parentheses: `Column { Text("Hello") }`
is the call `Column() { Text("Hello") }`. Keep the opening brace on the line of
the name. The block must start with a child call `Name(`, a nested call `Name {`,
`for`, `if`, `match` or a `ro`, `mut`, `consume` binding. A block that starts
otherwise is not a call; write `Column() { child }`. Empty braces are decided
when names are resolved ([D521](decisions/02-types.md#current-d521)): with a
record type `Column` in view `Column {}` is a record literal, otherwise it is
the call `Column() {}`. Explicit parentheses always name the function. In the
head of `if` and in the scrutinee of `match` the empty braces are not a form:
the result is `E_STMT_SEP_MISSING`. A lone `match 1 {}` is
`E_MATCH_NON_EXHAUSTIVE`, the completeness of `match`. A record
reading always wins: `Column { x: 1 }`, `Column { x }`, `Column { x, y }` and
`Column { ...c }` stay record literals. In the head of
`if` and `match`, keep the parentheses or enclose the call in its own, as in
`if (Column { Text("a") }).ok { … }`. After the closing brace a method chain
continues as after `Name() { … }`, on the same line or with the dot starting
the next line. The form changes the spelling only. What the block collects
is not decided by D512.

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

The program prints these lines.

```text
42
22
```

## Named arguments and default parameter values

In functions, methods and named tuples, declare required parameters or
fields before those with defaults.

At a call, supply required arguments only by position, from left to right.
Then override defaults by parameter name in any order, as in `by: 3`.
Argument expressions run in source order. An unknown name, binding a
parameter twice or placing a positional argument after a named one is
a compile error. In `scale(6, 3)`, the second argument is invalid because
`by` has a default. A block after `)` supplies the final parameter in the
declaration. That parameter must accept a function and may have a default.
Do not also pass it by name. The same rule applies to a trailing `fn`
during migration.

For `loc() { 1 }` to pass the block to `body`, declare `where CallerLoc = caller_loc()` before `body fn() -> int = seven`. If `where` comes last,
the compiler rejects the block. Use `loc(body: fn() -> int { 1 })` to
supply `body` by name and keep the default call site.

Each time a call omits an argument, the default expression is evaluated
at the call site. It can refer to earlier parameters and module constants.
A default can call a compile-time function with constant arguments.

> **Nova Oracle limitation.** The compiler can accept `x: 1` for a required
> parameter and allow `type BadOrder(a int = 7, b int)`. A default referring to a
> later parameter may fail only when used.

The same tail rule holds for record fields with a default
([D521](decisions/02-types.md#current-d521)).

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

The program prints these lines.

```text
12
18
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

> **Nova Oracle limitation.** A generic call can fail to infer a type from
> individual elements or reject an array spread. Even with `[int]`, the generated C
> call can have the wrong argument count.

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

> **Nova Oracle limitation.** Evaluation may be delayed until runtime, even for
> default arguments. Calls through a constant alias or local variable may fail to
> build. This also affects ordinary functions stored in variables. The compiler can
> accept runtime input for a `const` parameter and omit specialization.

The expression `size_of[T]()` gives the size of a type in bytes and
`align_of[T]()` gives its alignment. An array `[N]T` occupies `N` times
the element size and has the alignment of the element.
For a reference representation these queries measure the reference (D280).
Inline records and tuples include padding between fields and at the end.
A sum represented by value includes a tag and space for its largest variant. Opaque types, effects and protocols
have no specified concrete layout.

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
Export both the type and the method for other packages.
An instance method cannot use `priv(file)`. A visible method in the receiver type's module needs no separate import. Explicitly import
the module defining an extension. Equally applicable imported
extensions are ambiguous. See the modules chapter for package scope.
[Modules](modules.md) (D286, D287, D307, D457).

> **Nova Oracle limitation.** The compiler can accept `priv(file)` on an instance
> method and allow calls from another file of the same module.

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
For `key in collection` and `key !in collection`, evaluate the key first, then the collection, each once. Call `@contains` on the collection with that key (D519).
For `&&`, `||` and `??`, the right operand is evaluated only when
needed. Compound assignment evaluates the left side first.

[Evaluation order tests](../spec_tests/conformance/standalone/p1627_eval_order_hoisted_forms.nv).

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
not in a function declaration.

> **Nova Oracle limitation.** The annotation and call syntax are not fully supported.
> The compiler can reject `a.(f)(2)` and accept
> `f(a, 2)` contrary to D458. Storing `Account.new` in `ro f` can fail with
> `E_METHOD_VALUE_STATIC_UNSUPPORTED`. Use
> `ro f fn() -> Account = || Account.new(3)`. Without the explicit type, `f().total`
> can fail to build.

### Type parameters on methods

Receiver type parameters follow the receiver type name. A method’s
own type parameters follow the method name, as in
`fn VecIter[T] @map[U](f fn(T) -> U) -> MapIter[VecIter[T], T, U]`.
For an array receiver, declare the parameter in the element type,
as in `fn []gen[T] @map[U](f fn(T) -> U) -> []U`. [D35](decisions/03-syntax.md#current-d35)

To define a method for every type satisfying the `View` protocol,
put the bound directly on the receiver. In
`fn gen[View] @pair(other Self) -> bool`, `gen` is short for *generic*.
For a receiver of type `Panel[int]`, `other` requires that same
`Panel[int]`. Writing `other gen[View]` allows a different type that
satisfies `View`. The receiver mode and the meaning of `-> @` stay the
same. An applicable method of the concrete type takes priority.

In `fn gen[Next[T]] mut @collect() -> Vec[T]` the receiver's implementation
of `Next[T]` determines the element type `T`. For example, a method
`mut @next() -> Option[int]` supplies `T = int`.

Move each declaration from the prefix into the receiver type.
Replace `fn[T] T @id() -> T` with `fn gen[T] @id() -> T` and
`fn[T] []T` with `fn []gen[T]`. In a tuple, declare each parameter once,
as in `fn (gen[T], gen[U]) @swap() -> (U, T) => (@1, @0)`.
The receiver `(gen[T], T)` requires both elements to have the same type.
In `(gen[View], gen[View])` each element independently satisfies `View`.
[D145](decisions/02-types.md#current-d145) · [D355](decisions/02-types.md#current-d355) · [D514](decisions/02-types.md#current-d514)

For a user-defined receiver, infer the two sets of arguments independently
(D119). In `fn Box[T] @map[U](f fn(T) -> U) -> Box[U]`, the receiver
supplies `T`. In `w.map{|x| x.to_str()}` on a `Box[int]`, the parameter
`x` has type `int` and the closure result determines `U` as `str`.
The result is a `Box[str]`, so the next call on it starts with `T = str`.
A parameter of type `U` can also infer `U` directly from its argument.
Each distinct pair of types gets its own specialization. Repeating the
same pair reuses it.

For a blanket method, the specialization key includes the concrete receiver,
the selected declaration and the additional type arguments (D355 §3).
The declaring module within its package, receiver type, protocol and method
signature including the name identify the declaration. With the same selection
and substitution, changing comments, LF versus CRLF or import order preserves
the C symbol across declarations, definitions and calls.

Package sources are resolved before checking for duplicate method declarations
under D267. In the D420 example, the root replacement resolves the direct
and transitive dependencies on `tls` to one package node (D355).

Static methods on distinct type sets can overlap (D310, D355 §5).
For example, the sets {i32, i64} and {i64, u64} both admit i64.
Membership filters candidates without ranking the sets by size (D464).
If the visible candidates still tie under D84, the compiler reports
`E_OVERLOAD_AMBIGUOUS` at the call and lists them in a stable order.

A method type parameter can have its own bounds. If the arguments do not
determine `U`, supply it explicitly, as in `w.count[str]()` for a method
returning `Option[U]`. An explicit type must agree with the arguments.

> **Nova Oracle limitation.** A mismatched or missing type argument may cause an
> error only at build time.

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

> **Nova Oracle limitation.** Two embedded methods with the same name can prevent a
> build even without a call. In the example below, `audited.with_bonus(5)` works,
> but `audited.total` can fail during C compilation.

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

The program prints these lines.

```text
105
97
100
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

The program prints these lines.

```text
12
true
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

For `f32` and `f64`, `@compare` uses IEEE 754 `totalOrder`, with a negative
result for earlier encodings, a positive result for later encodings, and
zero for identical encodings. It orders `-0` before `+0`. Positive NaNs
follow positive infinity, with signaling before quiet and increasing payloads
within each class. Negative NaNs precede negative infinity and reverse both
NaN orderings. Explicit `@equal` uses IEEE arithmetic equality. Opposite
signed zeros are equal and have equal hashes. Every NaN compares unequal
under `@equal`, including to itself. These methods keep their respective
semantics under `Compare` and `Equal` constraints. All six primitive comparison
operators use IEEE arithmetic predicates, including in generic code
instantiated with either float type. Only `!=` is true for a pair with a NaN.
[D183](decisions/02-types.md#current-d183) ·
[D363](decisions/03-syntax.md#current-d363)

D109 provides `hash() -> u64` and `eq(other) -> bool` for `int`, `u8`, `char`, `bool` and `f64`.
Except on `bool`, use `lt`, `le`, `gt` and `ge` with an operand of the same type.
For strings, use `hash()`, `equal(other)` and `compare(other)` (D254).

[D237](decisions/02-types.md#current-d237) capitalizes the method name to form the prelude protocol name.
Domain-specific protocols such as `Consumable` can use other names.

| Former protocol | Protocol | Former method | Method |
|---|---|---|---|
| `Hashable` | `Hash` | `@hash` | `@hash` |
| `Comparable` | `Compare` | `@compare` | `@compare` |
| `Cloneable` | `Clone` | `@clone` | `@clone` |
| `Equatable` | `Equal` | `@equals` | `@equal` |
| `Printable` | `Display` | `@fmt` | `@display` |
| `DebugPrintable` | `Debug` | `@debug_fmt` | `@debug` |

Use `@equal` to implement `Equal`. The methods `@display` and `@debug`
take `mut f Fmt` ([D422](decisions/02-types.md#current-d422)).

`@to_str` is a blanket method. `fn gen[T] @to_str() -> str` declares
`T` on a bare receiver, once for every type. A concrete method of the
same name, such as `fn []u8 @to_str() -> Result[str, Utf8Error]`, takes
priority for its type.

In a generic bound, the compiler first resolves the protocol name.
If an unqualified former name fails to resolve, the compiler reports
`E_PROTOCOL_RENAMED` and suggests the replacement from the table.
If a user-defined protocol named `Printable` is in scope, `[T Printable]`
refers to it. In `#impl` on a type or method, a former name triggers
`E_PROTOCOL_RENAMED` even in this case. For example, the compiler suggests
`#impl(Display)` for `#impl(Printable)`.

For `ro a = 5`, use `a.eq(5)`. The checker rejects
`a.equal(5)` because `int` has no such method.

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
[D448](decisions/04-effects.md#current-d448) · [D493](decisions/04-effects.md#current-d493)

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
here is incompatible with the block type. The diagnostic is `E_INTERRUPT_WITH_TYPE`.

In the handler type `Effect[E, T]`, `T` specifies the type of the
`interrupt` value, which must be compatible with the block result.
`Effect[E]` means `Effect[E, never]` and rules out this exit.
The parameters of an operation in a handler literal are typed by the effect
declaration with the literal's own type arguments: `effect Fail[int] { fail(e)
-> never { interrupt e } }` has `e` of type `int`.
The diagnostics are `E_EFFECT_NEVER_INTERRUPTS` for such a factory and `E_HANDLER_DEAD_CODE` for code after the exit. D87 · [D61](decisions/04-effects.md#current-d61) · [D434](decisions/04-effects.md#current-d434) ·
`interrupt` is valid only inside a handler operation: a method of a handler
literal, or the lambda a `with` block installs. Anywhere else it is refused
with `E_INTERRUPT_OUTSIDE_HANDLER`.

[Executable example](effects.md#declaring-and-handling-effects).

## Restricting effects

In `forbid Net Fs { … }`, the compiler rejects direct operations of
`Net` or `Fs`, calls to functions whose signatures list either effect,
and attempts to install their handlers with `with`. If an indirect
call reaches a forbidden operation, the runtime raises an error there.

To forbid effects throughout a file, place `#forbid Net Fs` before the
`module` declaration. The list ends at the end of the attribute line.
Separate effects with spaces in both forms. Commas are invalid.
[Effects](effects.md) · [D63](decisions/04-effects.md#current-d63)

In a function type, a restriction is a guarantee of the slot. Write
`fn() Net Time forbid Exclusive -> ServerResponse` without a comma
before `forbid`. To pass a function value across a fiber boundary,
the slot must explicitly forbid every marker effect, including
`Exclusive`. For a row variable, use
the bound `[E forbid Exclusive]`. The row variable alone does not carry
the guarantee. Separate effects in a type argument with spaces, as in
`Handler[Net Time]`. Neither a type argument nor a named function's
own row can contain a restriction.
An explicit row bound `[E forbid X]` rejects a function argument whose
known row contains `X` (for example, `Db`), including at an explicitly instantiated call.

[D448](decisions/04-effects.md#current-d448) → [D493](decisions/04-effects.md#current-d493)

The examples of the decisions of this chapter write a named argument of an attribute as `name: value` ([D524](decisions/03-syntax.md#current-d524)); the Oracle refuses the former spelling with `=`.

### Static packs (D529, D530)

The last parameter `rest ...U` keeps a separate static type per
argument. `...rest []T` collects values into a vector (D69).
`rest.len()` and `for (i, element) in rest` use the static positions.
Fresh template parameters bind per position. Explicit outer parameters
remain shared. For a pack of functions, `rest.effects` is the union of
the positions' rows, including the empty union.

```text
type Handler alias fn(Request) E -> Response
fn routes(funcs ...Handler[E]) -> RouteTable[funcs.effects]
```

A wrapper declared as `preserve[E effects](table Table[E]) -> Table[E]`
carries the pack's row through its result when the argument type fixes
`E`, or when `E` is written explicitly. This applies to direct calls and
to names bound to the returned value.

A stand-alone `funcs.require_unique { |f| … }` statement checks one static key per position before code generation. Its parameterized D527 block has no call parentheses. Duplicate keys report both positions, including in release builds. The block does not run at runtime.

[D529](decisions/03-syntax.md#current-d529) · [D530](decisions/04-effects.md#current-d530)

In `fn example(first T, rest ...T)` the implicitly bound single T cannot
be reused as a pack template variable. Use `...rest []T` for a homogeneous
tail. An explicitly declared outer `[E effects]` remains shared in
`funcs ...Handler[E]`.
