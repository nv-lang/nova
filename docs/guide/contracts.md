# Contracts and formal verification in Nova

**English** | [Русский](contracts.ru.md)

Save this program as `spec_contract_example.nv` in a Nova package.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_contract_example.nv -->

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

On Linux, build and run the program from the directory containing the file.

```sh
nova build spec_contract_example.nv -o contracts-example
./contracts-example
```

It prints `42`. The caller must pass a
positive integer to `double_positive`. On normal return, `ensures`
checks that the returned value is greater than the argument. If you
pass `0`, the precondition fails and the program panics.

## When contracts are checked: at compile time and at run time

Ordinary `requires`, `ensures` and `invariant` checks apply in development
and release builds. The compiler may remove a check when it proves the
condition holds. If a check fails at run time, the violation is a panic.
A `requires` message such as `"got ${x}"` is evaluated on failure.

Prefix a clause or `assert` with `#debug` to limit it to development.
For builds, `--contracts=checked` keeps debug checks and
`--contracts=optimized` omits them. Ordinary checks remain in either mode
unless proved redundant.

Oracle 0.1.15 runs compile-time SMT verification on request. Use
`nova check --verify` to check a file with the verifier. Use
`nova build --verify` to enable proof-based removal of redundant checks
when building. Select an SMT backend for examples that need one.
[D24](../../spec/decisions/09-tooling.md#current-d24) ·
[D421](../../spec/decisions/09-tooling.md#current-d421) ·
[SMT backend selection](#smt-backend-selection).

## Contents

- [Quickstart](#quickstart)
- [Contract clauses](#contract-clauses)
  - [`requires`](#requires)
  - [`ensures` and `result`](#ensures-and-result)
  - [`old(...)` in `ensures`](#old-in-ensures)
  - [`decreases`](#decreases)
- [Verification attributes](#verification-attributes)
  - [`#verify`](#verify) — strict, compile error if unprovable
  - [`#unverified`](#unverified)
  - [`#pure`](#pure)
  - [`#trusted`](#trusted)
- [`#pure` function composition](#pure-function-composition)
- [Proof helpers](#proof-helpers)
  - [`assert_static`](#assert_static)
  - [`assume`](#assume)
  - [`calc { ... }`](#calc--)
- [Loop invariants](#loop-invariants)
- [Lemmas and `apply`](#lemmas-and-apply)
- [Opaque functions and `reveal`](#opaque-functions-and-reveal)
  - [`#opaque`](#opaque)
  - [`reveal fn_name`](#reveal-fn_name)
  - [`#fuel(n)`](#fueln)
- [Bounded quantifiers](#bounded-quantifiers)
- [Bit-vectors and overflow](#bit-vectors-and-overflow)
  - [`#nooverflow`](#nooverflow)
- [Trusted external functions](#trusted-external-functions)
- [SMT backend selection](#smt-backend-selection)
- [Cross-check verification (Z3 ↔ CVC5)](#cross-check-verification-z3--cvc5)
- [Contract syntax grammar](#contract-syntax-grammar)
- [Error reference](#error-reference)
- [Bootstrap limitations](#bootstrap-limitations)
- [Related documents](#related-documents)

---

## Quickstart

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_contract_withdraw_example.nv -->

```nova
module standalone.spec_contract_withdraw_example

#verify
fn withdraw(balance int, amount int) -> int
    requires amount > 0 && amount <= balance
    ensures  result == balance - amount
    ensures  result >= 0
{
    balance - amount
}

test "contracts quickstart: withdraw" {
    assert(withdraw(100, 30) == 70)
    assert(withdraw(50, 50)  == 0)
}
```

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_contract_reveal_example.nv -->

```nova
module standalone.spec_contract_reveal_example

#opaque #pure
fn double(x int) -> int
    requires x >= 0
    ensures  result >= 0
=> x * 2

#verify
fn caller_with_reveal(n int) -> int
    requires n >= 0
    ensures  result == n * 2
{
    reveal double
    double(n)
}

test "contracts quickstart: opaque + reveal" {
    assert(double(5) == 10)
    assert(caller_with_reveal(7) == 14)
}
```

---

## Contract clauses

Contract clauses appear between the parameter list and the `{` body
(or `=>` expression body). Multiple clauses of the same kind are
allowed and are conjoined.

### `requires`

A precondition. The SMT solver **assumes** it holds when verifying
the body. Callers must satisfy it.

```nova
#verify
fn safe_div(a int, b int) -> int
    requires b != 0
    ensures  result * b == a - (a % b)
{
    a / b
}
```

Multiple `requires` clauses are equivalent to a single conjunction:

```nova
#verify
fn clamp(x int, lo int, hi int) -> int
    requires lo <= hi
    ensures  result >= lo && result <= hi
{
    if x < lo { lo } else if x > hi { hi } else { x }
}
```

#### Range conditions: use `&&`, never a chain

To constrain a value to a half-open range, write the canonical conjunction
`lo <= i && i < hi` — **not** `lo <= i < hi`:

```nova
fn at(buf []int, i int) -> int
    requires 0 <= i && i < buf.len     // ✓ a real bounds check
=> buf[i]
```

A chained comparison such as `0 <= i < hi` is a **compile error**
(`E_CMP_CHAIN_UNSUPPORTED`) in Nova. It would otherwise parse as
`(0 <= i) < hi` = `bool < hi`, which is vacuously true — silently turning the
bounds contract into a no-op. Nova rejects the chain (and bool/unit operands of
`<` `<=` `>` `>=`, `E_RELATIONAL_OPERAND_NOT_ORDERED`) at parse/check time;
split into `&&` as shown (Plan 150 / D248).

### Self-access (`@field`, `@len()`) in method contracts

A **method** contract may refer to the receiver's own state. Read a field
with `@field`, or a built-in size accessor with `@len()` / `@cap()` /
`@byte_len()` / `@is_empty()` (the call form is interchangeable with the
field, `@len()` ≡ `@len`):

```nova
type Counter {
    count int
}

fn Counter @doubled() -> int
    requires @count >= 0
=> @count + @count
```

The SMT solver models the receiver as an entity `_self`; each `@field` becomes
an uninterpreted `_field_<name>(_self)`, so `@len` in `requires` and `@len` in
`ensures` denote the same term (consistent reasoning). Only **reads** are
allowed — a contract is an expression, so there is no way to write a field in
one.

When such a contract is unproven and fires at runtime, the violation message
renders the self-access **readably** — `requires failed: 0 <= i && i < @len` —
naming the actual field, not a placeholder (Plan 140.2 / D256 §Diagnostics).

Calling **any** method in a contract — `@method()` on the receiver, or
`obj.method()` on another value, including a chain (`a.b().c()`) — is encoded
as an uninterpreted function (UF), the same non-inlined path used for a
composed `#pure` free function: the UF's name is derived from the method,
its receiver is the UF's first argument. An unproven UF-condition is not a
compile error — it falls back to the ordinary runtime check (enforce-with-
elision), like any other unproven contract.

What **is** still required is that the called method be **pure** — no
effects, `mut` receiver, or non-terminating recursion without a
`decreases`. Purity is *inferred* the same way it is for a free function
(SCC analysis over the call graph, no attribute needed); an effectful
method in a contract remains a compile error. `#pure` is never required to
satisfy this — it exists for boundaries inference cannot reach (`extern`
fns) or as a voluntary explicit assertion.

### Bounds as an elidable contract (`Vec @index`)

`Vec[T] @index`/`mut @index` carry `requires 0 <= i && i < @len`, so an
out-of-bounds `v[i]` is a contract violation. This makes bounds an **elidable
contract** (D257), following the same enforce-with-elision model as any contract:

- a **provably** in-bounds access compiles with **no runtime check** (zero-cost);
- an **unproven** access keeps the check and aborts on OOB (in debug *and*
  release) — never silent UB.

The verifier proves an access in-bounds when the index is bounded by, e.g.:

```nova
fn sum_elements(v Vec[int]) -> int {
    mut total = 0
    for i in 0 .. v.len() {
        total = total + v[i]
    }
    total
}

fn at(v Vec[int], i int) -> int
    requires 0 <= i && i < v.len()
=> v[i]
```

To remove a check, the verifier must prove that the index is in bounds
at the access. A call that changes the vector length can invalidate a
previous proof. `@get`, `@first` and `@last` return `None` when the
element is absent.

### `ensures` and `result`

A postcondition. `result` refers to the return value of the function.
Multiple `ensures` clauses are all independently checked.

```nova
#verify
fn abs_val(x int) -> int
    ensures result >= 0
    ensures result == x || result == -x
{
    if x >= 0 { x } else { -x }
}
```

### `old(...)` in `ensures`

`old(expr)` captures the value of an expression **at the function
entry point**, before the body runs. Useful for mutation contracts.

```nova
#verify
fn increment(mut n int) -> int
    ensures result == old(n) + 1
{
    n = n + 1
    n
}
```

On Oracle 0.1.17, calling this function with a mutable variable set
to `4` triggers a postcondition panic instead of returning `5` when
built with `--contracts=checked` without `--verify` (plan 296, finding 65).

### `decreases`

Proves termination of recursive functions. The expression must
**strictly decrease** on every recursive call. The SMT solver checks
this as a well-foundedness obligation.

```nova
fn factorial(n int) -> int
    requires n >= 0
    decreases n
=> if n == 0 { 1 } else { n * factorial(n - 1) }

fn fib(n int) -> int
    requires n >= 0
    decreases n
=> if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
```

---

## Verification attributes

### `#verify`

When SMT verification is enabled, `#verify` requires proof of the
function contracts. If the solver cannot prove them, compilation fails.

```nova
#verify
fn sum_nonneg(a int, b int) -> int
    requires a >= 0
    requires b >= 0
    ensures  result >= 0
{
    a + b
}
```

### `#pure`

Marks a function as **pure** — no side effects, no effects in its
row. Pure functions (and methods) can be called freely inside contract
expressions (`requires`/`ensures`/`invariant`), where effectful calls are
forbidden.

Purity does **not** require this attribute: it is *inferred* automatically
for any function or method whose body is effect-free (SCC analysis over
the call graph — `const fn` in Rust is the closest analogue). `#pure` is
a voluntary, explicit assertion; the compiler never demands it as a way to
unlock contract composition. It matters at boundaries inference cannot see
through — an `extern`/FFI function has no Nova body to analyze, so its
purity (if any) must be declared, not inferred.

```nova
// No `#pure` needed here — the body is effect-free, purity is inferred.
fn is_positive(x int) -> bool => x > 0

#verify
fn safe_log(x int) -> int
    requires is_positive(x)    // inferred-pure call allowed in contract
    ensures  result >= 0
{
    x - 1
}
```

### `#unverified`

This attribute skips SMT verification for the function. Ordinary contract
checks still apply at run time in both build modes.

```nova
#unverified
fn safe_double(x int) -> int
    requires x > 0
    ensures  result == x * 2
=> x * 2
```

### `#trusted`

Used in two contexts:

**1. `with #trusted`** on a handler binding — skips axiom verification
for that handler, accepts contracts as axioms on faith:

```nova
type Counter effect {
    fn read() -> int
}

fn read_counter() Counter -> int => Counter.read()

fn trusted_read() -> int {
    ro handler = effect Counter {
        read() -> int => 42
    }
    with #trusted Counter = handler {
        read_counter()
    }
}
```

**2. `#trusted` on a function** containing `assume` — suppresses the
`trust-introduced` warning:

```nova
extern "nova" fn extern_fn() -> int

#trusted
fn call_ffi() -> int {
    ro result = extern_fn()
    assume result >= 0    // documented FFI postcondition
    result
}
```

---

## Pure function/method composition

Pure functions and methods compose freely in contract expressions — a free
function call is inlined (or UF-encoded if `#opaque`); a method call
(`obj.method()`, including a chain) is always UF-encoded, receiver as the
first argument. This lets you build reusable predicates without `#pure`,
as long as the body is effect-free (purity is inferred, see `#pure` above):

```nova
fn in_range(x int, lo int, hi int) -> bool => x >= lo && x <= hi

#verify
fn clamp_tight(x int) -> int
    ensures in_range(result, 0, 100)
{
    if x < 0 { 0 } else if x > 100 { 100 } else { x }
}
```

Effectful functions/methods in contracts are a compile error:

```
error: calling function `f` in a contract requires it to be pure
  (purity is inferred automatically for effect-free bodies —
  Plan 33.5 SCC inference, no attribute needed); `f` has effects
  and cannot be used in a contract
```

---

## Proof helpers

### `assert_static`

Inserts an **intermediate proof step** visible to the SMT solver.
Breaks a complex contract into smaller, independently verifiable
facts. Proven → elided (zero-cost, debug *and* release); unproven →
runtime check kept in debug *and* release (enforce-with-elision).

```nova
#verify
fn transfer(from int, to int, amount int) -> int
    requires amount > 0 && amount <= from
    ensures  result == from + to
{
    assert_static from - amount >= 0    // intermediate fact
    (from - amount) + (to + amount)
}
```

### `assume`

Injects a fact into the SMT context **without proof**. Use for
FFI postconditions or OS invariants the solver cannot see. Generates
warning `trust-introduced` unless inside a `#trusted` function.

```nova
extern "nova" fn device_read() -> int

#trusted
fn read_positive_from_device() -> int {
    ro v = device_read()
    assume v >= 0    // documented hardware guarantee
    v
}
```

### `calc { ... }`

A structured **chain of equalities** (or inequalities) that guides
the SMT solver step by step. Each step `== expr;` asserts equality
with the previous line. The solver checks each step independently.

```nova
#verify
fn double_is_double(x int) -> int
    ensures result == x * 2
{
    calc {
        x * 2;
        == x * 2;
    }
    x * 2
}
```

More complex chains can include arithmetic identities:

```nova
#verify
fn add_assoc_proof(a int, b int, c int) -> bool
    ensures result == true
{
    calc {
        (a + b) + c;
        == a + (b + c);    // associativity — Z3 proves each step
    }
    true
}
```

---

## Loop invariants

Write `invariant` before the loop block. This example checks at run time
that the sum and index stay nonnegative.

```nova
fn sum_nonneg_array(n int) -> int
    requires n >= 0
    ensures  result >= 0
{
    mut sum = 0
    mut i = 0
    while i < n
        invariant sum >= 0
        invariant i >= 0
    {
        sum = sum + i
        i = i + 1
    }
    sum
}
```

A loop can also state a termination measure with `decreases`:

```nova
fn countdown(n int) -> int
    requires n >= 0
    ensures  result == 0
{
    mut k = n
    while k > 0
        invariant k >= 0
        decreases k
    {
        k = k - 1
    }
    k
}
```

---

## Lemmas and `apply`

A `lemma` establishes a fact for verification. Put the lemma and the
function that uses `apply` in the same module.

<!-- contract-example: double-lemma -->

```nova
lemma double_lemma(x int)
    ensures result == x * 2
=> x * 2
```

The `apply` statement injects the postcondition of a lemma as a fact
into the current SMT context. This lets you chain lemma results:

<!-- contract-context: double-lemma -->

```nova
#verify
fn double_with_lemma(n int) -> int
    ensures result == n * 2
{
    apply double_lemma(n)
    n * 2
}
```

**Rules:**
- `apply` only works inside `#verify` functions.
- The verifier must prove the lemma before it can apply it.
- Duplicate `apply` of the same lemma in the same scope is a warning
  `W2402`.

---

## Opaque functions and `reveal`

### `#opaque`

`#opaque` on a `#pure` function hides its body from the SMT solver.
The solver treats it as an **uninterpreted function** (UF): it knows
the `requires`/`ensures` contracts but not the implementation.

This prevents matching-loop divergence in recursive functions and
gives control over which callers get access to the body-level proof:

<!-- contract-example: opaque-double -->

```nova
// REQUIRES_SMT_BACKEND z3

#opaque #pure
fn double(x int) -> int
    requires x >= 0
    ensures  result >= 0
=> x * 2
```

Without `reveal`, a caller can only use the declared `ensures`
(result ≥ 0), not that `result == x * 2`:

<!-- contract-context: opaque-double -->

```nova
// EXPECT_COMPILE_ERROR contract violation in `caller_no_reveal`

#verify
fn caller_no_reveal(n int) -> int
    requires n >= 0
    ensures  result == n * 2    // Z3 cannot prove — body is hidden
{
    double(n)
}
```

### `reveal fn_name`

`reveal fn_name` injects the body axiom of an `#opaque` function into
the current SMT scope. After `reveal`, the solver can use the full
body for proofs in that function:

<!-- contract-context: opaque-double -->

```nova
// REQUIRES_SMT_BACKEND z3

#verify
fn caller_with_reveal(n int) -> int
    requires n >= 0
    ensures  result == n * 2
{
    reveal double       // body axiom injected: double(x) == x * 2
    double(n)
}
```

**Scope:** `reveal` is function-local. It does not affect other
callers.

**Warnings:**
- `W2402` — `reveal` in a non-`#verify` function (no SMT context).
- `W2402` — duplicate `reveal` for the same name in the same scope.
- `W2403` — `reveal` for a function that is not `#opaque`.

### `#fuel(n)`

`#fuel(n)` on an `#opaque #pure` recursive function enables **N
levels of unrolling** in the SMT scope after `reveal`. Without fuel,
the opaque body axiom is non-recursive. With `#fuel(2)`, the solver
gets two unrolling levels — enough to prove properties of small
concrete inputs:

```nova
// REQUIRES_SMT_BACKEND z3

#opaque #pure #fuel(2)
fn count_down(n int) -> int
    requires n >= 0
    ensures  result >= 0
=>
    if n == 0 { 0 } else { 1 + count_down(n - 1) }

#verify
fn prove_base_case() -> int
    ensures result == 0
{
    reveal count_down
    count_down(0)      // fuel unrolls: count_down(0) == 0
}

#verify
fn prove_one_step() -> int
    ensures result == 1
{
    reveal count_down
    count_down(1)      // fuel unrolls: 1 + count_down(0) == 1
}
```

The fuel chain works by creating `N` intermediate UFs and chaining
them via axioms, following Dafny's approach.

---

## Bounded quantifiers

Nova supports **bounded quantifiers** — `forall`/`exists` over
concrete collections or index ranges. Unbounded universal quantifiers
are a compile error.

```nova
// REQUIRES_SMT_BACKEND z3

#verify
fn all_nonneg_sum(a int, b int, c int) -> bool
    requires a >= 0 && b >= 0 && c >= 0
    ensures  result == true
{
    a + b + c >= 0
}
```

Syntax for bounded quantifiers in contracts:

```nova
fn nonempty_range(n int) -> int
    requires n > 0
    requires forall i in 0..n : i >= 0
    ensures exists i in 0..n : i == result
=> 0
```

The collection after `in` must be an iterable (`[]T`, range, set,
map). The body must be `bool` and `#pure`.

---

## Bit-vectors and overflow

The verifier uses bit-vectors for fixed-width integers. At run time,
`+`, `-` and `*` panic when their result falls outside the type's range.
For modular arithmetic, use `wrapping_add`, `wrapping_sub` and
`wrapping_mul`.
[D423](../../spec/decisions/04-effects.md#d423-арифметическая-overflow-политика-примитив-overflowing_--trap-дефолт-для-всех-ints--nv-бланкеты-политик-plan-206-ф0ф1ф1bф2-2026-07-15).

```nova
// REQUIRES_SMT_BACKEND z3

#verify
fn low_byte(x u32) -> u32
    ensures result <= 255 as u32
=> x & 255 as u32
```

The verifier models `int` as an unbounded mathematical integer.
At run time, `int` has the signed 64-bit range.

**`int` overflow is a panic.** Signed `int` arithmetic (`+`, `-`, `*`)
that would exceed the 64-bit range **panics** at runtime — it never
silently wraps. This is what makes verification of `int` contracts
sound: the verifier reasons about `int` as an unbounded mathematical
integer, and a proven `ensures result == a + b` holds for every value
the function actually returns — because if `a + b` would overflow, the
function panics instead of returning a wrong (wrapped) result.

**Proven-safe overflow checks are elided.** Each `int` `+`/`-`/`*` compiles to an
always-on overflow check (`nova_int_checked_*`). When the Z3 backend proves the result
stays in the 64-bit range — from loop bounds, literals, or a `requires` — the check is
**removed** (zero-cost), exactly like an elided bounds check (D272, same enforce-with-
elision model). A loop-bounded `i + j` or a `requires`-bounded `a + b` emits a plain C
operator; an unprovable op keeps the check (debug *and* release). Without a proof the check stays.
Multiplication is nonlinear, so the solver may leave its check in place.

Bitwise operators `&`, `|`, `^`, `<<`, `>>` are available in contracts
on sized-integer operands (they remain unsupported on `int`).

**Signedness.** Unsigned types (`u8`/`u16`/`u32`/`u64`) and signed types
(`i8`/`i16`/`i32`) differ in comparison, division, remainder and
right-shift. The verifier picks the correct operator from the parameter
type: `i32` comparisons are signed (`-1 < 0` holds), `u32` comparisons
are unsigned (`0xFFFFFFFF > 0`). Signed division rounds toward zero;
`>>` on a signed value is an arithmetic shift.

**Casts between sized types.** `x as u32` resizes a bit-vector: a wider
target zero-extends an unsigned source and sign-extends a signed source;
a narrower target truncates the low bits. For example `(b as u32)` where
`b : u8` is always `<= 255`, and `(x as u8)` keeps only the low byte.

### `#nooverflow`

The attribute requires the verifier to prove that each `+`, `-` and
`*` on a fixed-width integer stays within its type's range.
An unproved obligation causes a verification error.

```nova
// REQUIRES_SMT_BACKEND z3

#nooverflow #verify
fn safe_add_u32(a u32, b u32) -> u32
    requires a <= 1000 as u32 && b <= 1000 as u32
    ensures  result == a + b
=> a + b
```

Here the precondition bounds `a` and `b` so their sum cannot exceed
`2^32 - 1` — the overflow obligation is discharged. Without a bounding
`requires`, `a + b` could overflow and `#nooverflow` rejects the
function at compile time.

`#nooverflow` requires an SMT backend with bit-vector support
(`REQUIRES_SMT_BACKEND z3`); the trivial backend reports the
bit-vector theory as unsupported.

---

## Trusted external functions

An `extern` fn (`extern "nova" fn` / `extern "C" fn`) with contracts requires
`#trusted`. The contracts are
registered as **axioms** — callers receive the `ensures` as
assumptions without proof. The compiler does not verify the body
(there is no Nova body to check).

```nova
#trusted
extern "nova" fn device_read() -> int
    ensures result >= 0

fn read_count() -> int => device_read()
```

---

## SMT backend selection

Nova has two verification backends:

| Backend | Activated by | Capabilities |
|---|---|---|
| **Trivial** | default | Constant-folding, linear bounds on single binary ops. Fast, no Z3 dependency. |
| **Z3** | env `NOVA_SMT_BACKEND=z3`, or the `--backend z3` flag on `nova contracts verify` | Full LIA + EUF + bounded arrays. Required for opaque/reveal, complex arithmetic chains, loop invariants. |

Tests that require Z3 use the marker `// REQUIRES_SMT_BACKEND z3` —
the test runner skips them when Z3 is unavailable.

Timeout per function: default 2 seconds. Override locally:

```nova
#verify_timeout(10000)
#verify
fn nonnegative_identity(x int) -> int
    requires x >= 0
    ensures result >= 0
=> x
```

---

## Cross-check verification (Z3 ↔ CVC5)

Cross-check is a **CI-only soundness safety net**: it re-runs every
verification condition through two *independent* solver paths and fails
the build if their definite answers disagree. It is the second line of
defence after the soundness-regression suite (Plan 33.8) — the
regression suite catches *known* bug classes, cross-check catches
*unknown* ones.

The two paths are deliberately independent:

- **Z3** — through the FFI backend.
- **CVC5** — through a *textual* SMT-LIB v2 script fed to the `cvc5`
  binary as a subprocess.

The textual path shares no code with the Z3-FFI translation, so it is
also a second independent *encoder*. An encoding bug that silently
dropped a formula on the Z3 side (the class of bug found in Plan 33.8)
would be caught here even without a second solver.

### Running it

```sh
# Build with the Z3 backend, install cvc5 on PATH (or point NOVA_CVC5
# at the binary), then:
NOVA_CROSSCHECK=1 nova test . --filter contracts
```

`NOVA_CROSSCHECK=1` takes priority over `NOVA_SMT_BACKEND`. Normal
compilation (`nova build` / `nova check`) is **unaffected** — it keeps
using a single solver, so developer compile times do not grow.

If `cvc5` is not found the run degrades gracefully to "Z3 only" with a
warning — cross-check simply does not happen, the build does not break.

### What counts as a disagreement

Only a **definite** disagreement gates: one path says `Proven` (unsat),
the other says `Disproved` (sat). Any `Unknown` / timeout on either side
is normal (the solvers have different performance profiles) and is
**not** an error.

A disagreement is reported as compile error `E2412` with the function,
the VC, both verdicts, the counterexample, and the SMT-LIB script for
manual reproduction. It is soundness-critical: one path produced a wrong
answer, so the verifier may have declared a false `Proven`.

### CI gate

The `contracts-crosscheck` workflow runs the whole contracts corpus
under `NOVA_CROSSCHECK=1` and requires **0 disagreements** for merge.
`NOVA_CROSSCHECK_LOG=<file>` makes every disagreement append a line to
that file (the corpus is compiled process-per-file, so the file is the
cross-process aggregation point the gate checks).

---

## Contract syntax grammar

```
contract-clause  = requires-clause
                 | ensures-clause
                 | decreases-clause

requires-clause  = 'requires' bool-expr
ensures-clause   = 'ensures'  bool-expr
decreases-clause = 'decreases' expr

fn-contracts     = contract-clause*

loop-invariant   = 'invariant' bool-expr
loop-decreases   = 'decreases' expr

calc-block       = 'calc' '{' calc-step+ '}'
calc-step        = expr ';'
               | ('==' | '<=' | '>=' | '<' | '>') expr ';'

reveal-stmt      = 'reveal' ident
apply-stmt       = 'apply' ident '(' expr-list ')'
assert-static    = 'assert_static' bool-expr
assume-stmt      = 'assume' bool-expr

quantifier-expr  = 'forall' ident 'in' expr ':' bool-expr
                 | 'exists' ident 'in' expr ':' bool-expr

old-expr         = 'old' '(' expr ')'
result-ref       = 'result'                  // only in ensures
```

**Attribute summary:**

| Attribute | On | Meaning |
|---|---|---|
| `#verify` | fn | Require proof when SMT verification is enabled |
| `#unverified` | fn | Skip SMT; contracts enforced at runtime in debug **and** release (unproven) |
| `#pure` | fn | Explicit pure declaration (no effects); usable in contract expressions. Voluntary — purity is inferred automatically for effect-free bodies; needed only where inference can't reach (`extern` fns) |
| `#nooverflow` | fn | Add overflow proof obligations for every `+`/`-`/`*` on sized integers |
| `#trusted` | fn / `with` binding | Accept contracts as axioms without proof |
| `#opaque` | `#pure` fn | Hide body from SMT; require `reveal` to expose |
| `#fuel(n)` | `#opaque #pure` fn | N-level recursive unrolling after `reveal` |
| `#verify_timeout(ms)` | `#verify` fn | Override per-function SMT timeout |
| *(no attribute)* | fn with contracts | Soft mode: SMT tries, failure → W2401/W2402 warning + runtime check in debug **and** release |

---

## Error reference

| Code | Message | Cause |
|---|---|---|
| `W2401` | `contract not verified statically` | SMT returned Unknown or timed out; falls back to runtime check |
| `W2402` | `unverified: ...` | Various: dead lemma, duplicate apply/reveal, reveal in non-verify context |
| `W2403` | `opaque: ...` | `reveal` for non-opaque fn, `#fuel(0)`, dead `#opaque` (never revealed) |
| `E2401` | `unsupported expression in contract` | match, lambda, tuple literal, or other construct the SMT encoder cannot represent at all (calls — free fn or method — are always encodable; an *effectful* callee is instead a dedicated "requires it to be pure" compile error, not E2401) |
| `E2402` | `contract violation` | SMT disproved the contract (found counterexample) |
| `E2412` | `cross-check disagreement` | Z3 and CVC5 returned opposite definite verdicts for a VC (cross-check mode only) |
| `trust-introduced` | warning | `assume` outside `#trusted` context |

---

## Bootstrap limitations

| What does not work / is deferred | Plan |
|---|---|
| SMT cache + incremental verification | [D114](../../spec/decisions/09-tooling.md#d114) (V2) |
| Parallel verification via `rayon` | [D114](../../spec/decisions/09-tooling.md#d114) (V2) |
| Loop invariants with Z3 — full inductive reasoning | Plan 33.x V2 |
| `forall`/`exists` in loop invariants | Plan 33.x V2 |
| Effect-aware contracts (`ensures Db.balance(...) == ...`) | [D24](../../spec/decisions/09-tooling.md#d24) / [D120](../../spec/decisions/04-effects.md#d120) (partial in V1) |
| Recursive `lemma` bodies (structural induction) | Research / V3 |
| Non-linear arithmetic in contracts | Z3 can sometimes handle; no static guarantee |
| Floating-point reasoning | Not planned |
| String predicates beyond `len()` and equality | Not planned for V1 |
| `#fuel(0)` is a warning (`W2403`) — use omitting `#fuel` instead | By design |

---

## Related documents

- [`spec/decisions/09-tooling.md`](../../spec/decisions/09-tooling.md) —
  D24 / D89 / D111 / D112 / D113 / D114 / D116 (contracts, SMT, test tooling)
- [`spec/decisions/04-effects.md`](../../spec/decisions/04-effects.md) —
  D120 (`#pure` views + axioms), D115 (axiom binders)
- [`docs/plans/33.9-opaque-reveal-fuel.md`](../plans/33.9-opaque-reveal-fuel.md) —
  `#opaque` / `reveal` / `#fuel(n)` implementation (Plan 33.9)
- [`docs/plans/33.14-z3-cvc5-crosscheck.md`](../plans/33.14-z3-cvc5-crosscheck.md) —
  Z3 ↔ CVC5 cross-check implementation (Plan 33.14)
- [`nova_tests/contracts/`](../../nova_tests/contracts/) —
  ~280 contract verification tests
- [`nova_tests/doc/f23_contracts_positive.nv`](../nova_tests/doc/f23_contracts_positive.nv) —
  basic contracts doc-example
- [`nova_tests/doc/f24_infer_contracts_positive.nv`](../nova_tests/doc/f24_infer_contracts_positive.nv) —
  inferred contracts doc-example
- [`nova_tests/doc/f25_mutation_contracts_positive.nv`](../nova_tests/doc/f25_mutation_contracts_positive.nv) —
  mutation contracts doc-example
- [`nova_tests/expected_runtime/`](../nova_tests.old/expected_runtime/) —
  runtime contract violation tests (`contracts_*.nv`)
