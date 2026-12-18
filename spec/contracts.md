# Contracts

> The English and Russian editions carry equal authority.

[Specification contents](nova-spec.md)

Use preconditions and postconditions to state what the caller and the function each guarantee.

## Preconditions and postconditions

Write contract clauses after the result type, before `{` or `=>`. The
caller must satisfy the `requires` preconditions. On normal return the
function must satisfy the `ensures` postconditions. You can repeat a
clause of either kind. All conditions must hold. In the example below,
`double_positive(21)` returns `42`. Passing `0` violates the precondition
before the body runs.

In a postcondition, `result` denotes the returned value and `old(expr)`
denotes the value of the expression on entry. If a function increments `mut n int` by one, `result == old(n) + 1` compares the result with the original value plus one. In a method contract or type invariant, use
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

The program prints one line.

```text
42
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

If the compiler cannot prove `assert_static`, it can report `assert-static-unverified`. A successful runtime check provides no static proof.

> **Nova Oracle limitation.** Both quantifiers work in `requires`. In
> `assert_static` they may pass checking but fail during code generation.