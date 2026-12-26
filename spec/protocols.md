# Protocols and generics

> The English and Russian editions carry equal authority.

[Specification contents](nova-spec.md)

Use a protocol to describe the operations a type provides. Use bounds to restrict the types a generic declaration accepts.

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
as in `[T protocol { @size() -> int }]`. An anonymous protocol on an ordinary parameter is an error (`E_ANON_PROTOCOL_PARAM`). [D53](decisions/02-types.md#current-d53) · [D72](decisions/02-types.md#current-d72) ·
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
D176 · [D464](decisions/10-overloading.md#current-d464)

> **Nova Oracle limitation.** The checker can miss a mismatch in the result type or
> receiver mode. A result type mismatch can still prevent a build.

A method without a body requires an implementation. A body written as
`=> expr` or `{ … }` provides a default. The type's own implementation
takes precedence. A parameter `x Measured` or bound `[T Measured]` makes
the default available without `#impl(Measured)`. A direct call on the
concrete type needs `#impl(Measured)` to obtain the default from the
protocol. [D183](decisions/02-types.md#current-d183)

For protocol and method names and when `E_PROTOCOL_RENAMED` applies, see [D237](decisions/02-types.md#current-d237).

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

> **Nova Oracle limitation.** The compiler may accept a function returning
> `Measured` where `Detailed` is required. Returning a record as a protocol can
> cause a link error or, for a `ro` result, a C compilation error.

If the slot takes a protocol, the function cannot demand a particular
nominal record or sum type in that position. In the reverse direction
the concrete type must satisfy the function's protocol.

For each method pair, parameter and result types after substitution of
`Self` and receiver modes must match exactly. In parameter position the
method provided by the slot protocol may use only effects allowed by
the corresponding method required by the callee. For the function
itself, the supplied row must fit within the expected row. An empty
closed row admits only a pure function.

When a parameter or result is itself a function, repeat the coverage,
method signature and effect checks at each level, according to the
position of the nested type.
For example, given a slot of type `fn(fn(Alpha) -> int) -> int` and a function
of type `fn(fn(Bravo) -> int) -> int`, compare the methods of `Alpha` and `Bravo` too.
If both require `one` but its parameter is `int` in one protocol and
`str` in the other, the substitution is invalid. If the types cannot
be compared, for example because of erasure, this check alone does
not reject the substitution.

[D497](decisions/02-types.md#current-d497) · [D448](decisions/04-effects.md#current-d448)

> **Nova Oracle limitation.** For nested functions the compiler can accept both
> directions for `Measured` and `Detailed` and overlook mismatched method parameters
> in `Alpha` and `Bravo`.

## Type parameters and bounds

Write type parameters in square brackets after the function or type
name, as in `fn identity[T](x T)`. The call `identity[int](7)` supplies
the type argument explicitly. In `fn []gen[T] @map[U]` the receiver
determines the element type `T`. The explicit argument in `xs.map[int](f)`
sets `U`. D27 covers the array forms `[]T` and `[N]T`.

The bound `[T Measured]` requires the concrete type to satisfy the
protocol. Combine bounds with `+` to require all of them. An effect
cannot serve as a bound. Every parameter in a list is visible in all
bounds in that list. Both `[G Source[T], T]` and `[T, G Source[T]]`
allow the same dependency.

After required parameters, supply default types with forms such as
`[T = int]` or `[T Numeric = int]`. A default cannot refer to a later
parameter.

> **Nova Oracle limitation.** The compiler may accept a reference to a later type
> parameter in a default.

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
arguments uses explicit types, call arguments and defaults. [D16](decisions/03-syntax.md#current-d16) · [D72](decisions/02-types.md#current-d72) ·
[D27](decisions/03-syntax.md#current-d27).

> **Nova Oracle limitation.** The compiler may not infer the type of `Vec.new()`
> from a later `push` and can reject the annotation `[]int`. Specify `Vec[int]` or
> call `Vec[int].new()`.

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
winner the call is ambiguous.

> **Nova Oracle limitation.** A call with one applicable overload can fail to build.
> The same error can also occur when no overload applies or the call is ambiguous.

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

[D84](decisions/10-overloading.md#current-d84) · [D464](decisions/10-overloading.md#current-d464).

> **Nova Oracle limitation.** A lone `[T]` can accept a type that requires
> consumption. With `[T consume]` the compiler can demand consumption even for a
> borrowed parameter.

### Declaring a type parameter at first use

To take two values that can each be measured, write a bound on each
input. The word `gen` is short for *generic*. The call determines
the concrete types.

| Parameters | Accepted arguments |
| --- | --- |
| `x gen[Measured], y gen[Measured]` | Any two types satisfying `Measured`. |
| `x gen[T Measured], y T` | Two values of the same type satisfying `Measured`. |
| `x gen[T], y T` | Two values of the same type with no declared bound. |

Declare `T` at first use, then write just `T`, including in the result.
Redeclaring it or referring to it before that declaration is an error.
If the name in `gen[T Measured]` is unnecessary, the compiler warns
and suggests `gen[Measured]`. It counts references throughout the
signature, body and contracts. There is no such replacement for `gen[T]`.

A bound in an explicit list can refer to any parameter in that list
under D72. Both `[K, T From[K]]` and `[T From[K], K]` are valid.
The receiver `(gen[T From[K]], gen[K])` refers to `K` before its
inline declaration and produces `E_GEN_FORWARD`.

At a call, supply types from the function or method's explicit list first,
then types for named `gen` inputs in declaration order. The receiver
type and anonymous parameters are inferred. For example, given
`fn pick[U](x gen[Measured], y gen[T], z U) -> ro T`, the call
`pick[int, str](item, "x", 1)` sets `U = int` and `T = str`.
The type of `item` must satisfy `Measured`.
In a tuple receiver, `(gen[T View], T)` requires the same type for both elements. Each occurrence of `gen[View]` introduces an independent parameter.
[D514](decisions/02-types.md#current-d514)

> **Nova Oracle limitation.** If the compiler lacks support for `gen`,
> declare independent parameters as `[T Measured, U Measured]` and
> write `x T, y U`. For a shared type, use `[T Measured]` and `x T, y T`.

### Hidden result type

For `fn make() -> gen[Measured]`, the implementation selects one concrete
type satisfying `Measured` per specialization. All paths that return a
value must yield that type. Returning `Panel` on one branch and `Label`
on another is an error even if both satisfy `Measured`. The type must
be known at compile time.

Repeated calls to the same specialization yield the same hidden type.
Callers can rely on the guarantees of `Measured`. The result keeps its
concrete representation without dynamic boxing. Callers cannot specify
the hidden type. Matching bounds on an input and the result do not link them.

Introducing a name in the result, as in `-> gen[T Measured]` or
`-> gen[T]`, is an error. For a caller-selected type, write
`fn make[T Measured]() -> T`. To tie the result to an input, write
`fn copy(x gen[T Measured]) -> T`. An ordinary protocol value still
uses `-> Measured`.
[D515](decisions/02-types.md#current-d515)

> **Nova Oracle limitation.** If the compiler lacks support for hidden
> results, you can name the concrete type explicitly. That makes it
> visible to callers.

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

Such a method takes the set as the bound of its receiver. In
`fn gen[T Ints] @checked_add(rhs T) -> Option[T]` the bound `Ints` makes
the method available on every member. Lookup follows the concrete
receiver, so for `a i32` the call `a.checked_add(b)` accepts only a `b`
of type `i32`.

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

The program prints these lines.

```text
7
7
42
```

The examples of the decisions of this chapter write a named argument of an attribute as `name: value` ([D524](decisions/03-syntax.md#current-d524)); the Oracle refuses the former spelling with `=`.

[D514](decisions/02-types.md#current-d514). During traversal from the receiver through the input parameters, the first free reserved name introduces a parameter of its category. Explicit parameters are visible from the start. The result and body do not introduce ordinary type parameters.

[D515](decisions/02-types.md#current-d515). A hidden concrete result exposes its declared protocol bound and its effect row. The caller must declare the effects required when using that bound under D530.

[D524](decisions/03-syntax.md#current-d524). Write an attribute’s named argument as `name: value`. The colon identifies the parameter of the attribute declaration.
