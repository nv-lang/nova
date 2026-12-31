<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.20 (alpha)

Oracle 0.1.20 adds typed attributes, compile-time traversal of records
and sum types, and static function packs. Upgrading from 0.1.19 requires
changes to named attribute arguments, native pointer access, some effect
signatures, built-in unwrap calls and folds with mutable accumulators.

<!-- PLACEHOLDER LINKS: the zero SHA 0000000000000000000000000000000000000000
     is replaced with the verified source commit for oracle-v0.1.20. -->

## Upgrading

- Update the compiler, standard library and native runtime together.
  Rebuild native code against the matching headers. Check application,
  generated and dependency sources, and build each target and feature
  configuration you ship.
- Check the versions in your application lockfile. The examples use
  [Polaris 0.4.0](https://github.com/nv-lang/nova-polaris/tree/v0.4.0),
  [HTTP 0.5.2](https://github.com/nv-lang/nova-http/tree/v0.5.2),
  [Compress 0.4.1](https://github.com/nv-lang/nova-compress/tree/v0.4.1),
  [TLS 0.5.0](https://github.com/nv-lang/nova-tls/tree/v0.5.0) and
  [SOCKS 0.2.0](https://github.com/nv-lang/nova-socks/tree/v0.2.0).
  Older packages can fail on attribute syntax or missing effect imports.
  Resolve dependencies from the published tags and repeat the build
  from a clean checkout with the resulting lockfile, an empty package
  cache and local overrides disabled.
- Under [D524](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/03-syntax.md#current-d524), change named attribute arguments from
  `name = value` to `name: value`. Start with diagnostics reporting
  `E_ATTR_ARGUMENT_EQUALS`. Review built-in directives and user-defined
  attributes alike.

  | Previous spelling | Replacement |
  |---|---|
  | `#stable(since = "1.0")` | `#stable(since: "1.0")` |
  | `#serde(rename = "x")` | `#serde(rename: "x")` |
  | `#ui(order = 1, hidden)` | `#ui(order: 1, hidden)` |

  Keep flags such as `hidden` and `#serde(default)`, positional
  directives such as `#since("1.0")`, comparison operators, strings,
  declaration defaults and assignments as written. Review the resolved
  revisions in `nova.lock.toml` and use dependencies whose sources pass
  the new checker. Local overrides can hide failures in the lockfile.
- Under [D483](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/02-types.md#current-d483), use `p*.field` or `p*.method()` when the field
  or method belongs to the pointee. Check native bindings and pointer
  wrappers for former implicit dereferences.
- Under [D526](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/03-syntax.md#current-d526), call `.source()` on a `js!` value where your
  code expects `str`. Use the literal form for typed source and adapt
  APIs that should accept `JsCode`, `CssCode` or `HtmlCode`.
- Remove repeated field declarations from record types, sum variants
  and named tuples. In a record literal, keep one explicit initializer
  per field. For example, replace `{ ...src, x: 2, x: 3 }` with
  `{ ...src, x: 3 }` if 3 is the intended value. A single explicit
  initializer can override the field copied from `src`.
- Keep `fold(0, combine)` and `sum(0)` for value accumulation.
  `fold` requires an `Independent` seed type and `sum` requires an
  `Independent` element type. Add `A Independent` to generic wrappers
  that forward an accumulator by value. Moving a binding alone does
  not prove independence. For an array that can grow, a map, a
  `StringBuilder` or a record containing mutable heap state, use
  `fold_into(acc, update)` on the sequence, lazy adapter or iterator.
  Pass a mutable caller-owned binding and a callback of type
  `fn(mut A, T) -> ()`. The call returns `()`; read the result from
  `acc`. For example, `values.fold_into(out, push_double)` updates
  the existing `out` binding. A read-only binding or a temporary cannot serve as that
  mutable place. Each element updates the same accumulator in order.
  Empty input leaves it untouched. See [D38](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/03-syntax.md#current-d38).
- Audit effect signatures on callbacks, wrapper types and factory
  results. A closed callback slot gives an upper bound on ordinary
  effects. A pure callback fits an effectful slot, and a slot with an
  empty row requires a pure callback. If a callback performs `Db`,
  change a pure slot from `fn() -> int` to `fn() Db -> int` where that
  effect is part of the API. Handle `Db` at calls through the slot or
  declare it in the caller's row. For an API that accepts callbacks
  with different rows, use an effect parameter such as
  `[E effects](f fn() E -> int)` and declare `E` where the API invokes
  the callback. Keep the effect row on a factory
  result too. For a wrapper that preserves its input's callback row,
  change the result from `Table[()]` to `Table[E]` and return a callback
  with that row.

  ```nova
  type Table[E effects] value { ro dispatch fn() E -> int }

  fn preserve[E effects](table Table[E]) -> Table[E] =>
      { dispatch: table.dispatch }
  ```

  If a callback performs `Db`, annotate the record binding as
  `Input[Db]` or let an unconstrained named literal such as
  `Input { read: db }` infer the row. A bare `Input` annotation
  denotes `Input[()]`, so a binding or parameter with that annotation
  requires a pure callback.

  Run `nova --strict-effects check path/to/src` with your source path
  and build natively to check the effect contracts and generated code. See [D448](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d448)
  and [D530](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d530).
- A row bound such as `[E forbid Db]` rejects a callback with a
  statically known `Db` effect with `E_EFFECT_ROW_FORBID_BOUND`, both
  when the row is inferred and when it is supplied explicitly. For `run[E forbid Db](f fn() E -> ())`,
  replace `run(db_callback)` or `run[Db](db_callback)` with a callback
  whose row omits `Db`, for example `run(io_callback)` when the work
  requires only `Io`. If the work needs `Db`, move it outside the
  bounded callback and pass the result in. A surrounding handler
  cannot remove the restriction on the callback's row. Use a lexical
  `forbid Db { ... }` block to guard operation execution in its scope.
  See [D493](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d493)
  and [D63](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d63).
- Bring effect names into scope in signatures and `with` headers.
  For example, use `import std.os.{Proc, real_proc}` for
  `with Proc = real_proc()`. Importing the factory alone leaves
  `Proc` out of scope. With a module import such as `import std.os`,
  write `os.Proc`. If you rename an imported effect, use the written
  alias in that file. See [D289](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/07-modules.md#current-d289).
- For `E_HANDLER_VALUE_TYPE` under [D523](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d523), put the
  lambda directly in the `with` header or build an `effect` literal.
  If a binding, parameter or factory carries a reusable handler, give
  it type `Effect[E]` or `Effect[E, IRT]` for the handled effect and
  interrupt result. For example, return `Effect[Fail[int], int]`
  from a factory that produces an `effect Fail[int] { ... }` handler
  that interrupts with an integer, and install it with
  `with Fail[int] = make_handler() { ... }`.
- Replace built-in `Option.unwrap()` and `Result.unwrap()` calls
  reported as `E7320`. Under [D85](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d85), use `match`
  to handle absence or failure locally, or `?` to return the wrapper
  early from a compatible function. Use `!!` to propagate through
  `Fail[E]` for `Result[T, E]` or `Fail[RuntimeNoneError]` for
  `Option[T]`. An exported function must handle that failure locally
  or declare a compatible effect. For `E_THROW_TYPE_MISMATCH`, check
  the payload type on both the handler and the function signature.
  This change applies to the built-in methods, including through
  transparent aliases. User-defined methods named `unwrap` remain available.
- For `E_NEVER_HANDLER_RETURN`, examine every path of the handler
  for an operation declared to return `never`. Use `interrupt value`
  to leave the handling scope with a result, or end the path with
  another non-returning operation. Check conditional paths that fall
  through or execute `return`. See [D61](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d61).
- In strict tests that need a real clock, import
  `std.time.duration.{Time, real_time}` and wrap the clock-dependent
  code in `with Time = real_time() { ... }`. A missing handler is
  reported at the call as `E_UNDECLARED_TRANSITIVE_EFFECT`.
  See [D414](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/06-concurrency.md#current-d414).
- Match the effect, its type arguments and its operation signatures in
  `with`. A bare `with Fail` header can bind a payload type from throws
  in its block that reach the header. If the typed payload comes from
  a called function, write the type explicitly in the header, such as
  `with Fail[int]`. For a precomputed literal that reads the payload,
  also write the type on the literal.
- Recheck execution markers. Declare the execution permissions used by
  a callback or factory in the appropriate contract. Keep synchronous
  requirements separate from operations used later through the returned value. If the selected
  `Counter.direct()` operation detaches, change the signature of its
  ordinary caller from `fn launch() -> int` to `fn launch() Detach -> int`
  and carry the permission through its callers. For code that must work
  under `forbid Detach`, choose an operation whose implementation does
  not detach.
- If a test relied on `EXPECT_TIMEOUT_MS` to set the native build
  limit, set `nova test --timeout SECONDS` for each compiler and linker
  invocation, including split builds. Use `// EXPECT_TIMEOUT_MS N` to
  pin the executable limit in milliseconds, or omit it to use the CLI
  limit for execution as well. If CI needs a single wall-clock deadline
  for the whole command, set it in the job or its wrapper.
- Update exhaustive `TypeShape` matches. Keep `Int` for `int` and add
  `I8` through `I128` for fixed-width signed integers. If an `Int` arm
  previously classified all signed integers, use
  `Int | I8 | I16 | I32 | I64 | I128` for that arm. Give unsigned
  integers (`Uint`, `U8` through `U128`) and floats (`F32`, `F64`)
  arms as appropriate. For code that only needs the bit width, use
  `shape.bits()`, which returns `Some(128)` for `I128` or `U128`
  and `None` for nonnumeric shapes.
- Recheck sorting and ordered keys that use float `Compare`. It
  places negative zero before positive zero and orders NaNs under IEEE
  total ordering. Where `a.compare(b) == 0` was meant to test
  arithmetic equality, use `a == b`. Recheck code that uses `min` or
  `max` to select an operand: one NaN leaves the numeric operand,
  two NaNs produce a canonical NaN, and for opposite signed zeros
  `min` returns negative zero and `max` returns positive zero. Use
  `normalize_nan()` when your format requires a canonical NaN bit
  pattern.

- Check element types at calls to `items.clone()`. Both `[]T` and
  `Vec[T]` require `T` to implement `Clone`. For a record containing
  only strings, add `#impl(Clone)` to the record. A generic wrapper
  that clones its element needs a bound such as `[T Clone]`.
- Keep resource types out of effect rows. For example, write
  `fn move_child(consume c Child) -> Child => c`. A second `Child`
  before the arrow is interpreted as an effect and rejected.
- Pass a writable binding to a `mut Option[T]` parameter. If the
  argument is a temporary such as `Some(write)`, bind it to a local
  `mut` variable first so the caller can observe the updated value.

## Changed

- In `nova test`, `EXPECT_TIMEOUT_MS` sets the executable's time limit.
  Each native compiler and linker invocation uses `--timeout` in seconds.
  For example, with `--timeout 60` and `EXPECT_TIMEOUT_MS 5000`, a
  14-second compilation leaves the full five seconds for execution.
  Without the marker, the executable also uses `--timeout`.

- **Breaking:** Named attribute arguments and pointee access require
  the explicit spellings in Upgrading.
- **Breaking:** `js!` produces `JsCode`. Use `.source()` to recover
  the literal text.
- **Breaking:** Folds reject seed types with shared mutable state even
  when ownership of the binding is transferred. Use the in-place fold
  for those accumulators.
- **Breaking:** Effect checks account for inferred effects at known
  private calls and for rows carried by typed arguments, receivers,
  fields and factory results. Static packs can keep a separate row per
  position or use one explicitly shared row. Empty closed callback rows
  reject effectful callbacks. `Detach` is checked as a static permission,
  including at handler operation calls.
- **Breaking:** Effect names in signatures and `with` headers must
  be visible in the current file. Handler installation checks that the
  value is a handler of the effect and instantiation in the header.
- **Breaking:** Repeated field declarations in records, sum variants
  and named tuples, and repeated explicit initializers in a record
  literal, are rejected. Keep one declaration or explicit initializer
  per field. A single explicit override of a spread field remains valid.
- **Breaking:** Runtime numeric reflection distinguishes the exact
  declared primitive types. Float `Compare` uses IEEE total ordering,
  including signed zeros and NaNs. Arithmetic `Equal` retains IEEE
  equality and equal signed zeros hash alike. Float min and max have
  deterministic NaN and signed-zero behavior. See [D438](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/02-types.md#current-d438)
  and [D239](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/02-types.md#current-d239).
- Bit-preserving float operations retain NaN payload and quiet/signaling
  bits, with sign changes where required by the operation.
  `normalize_nan()` on `f32` and `f64` returns the canonical positive
  quiet NaN and preserves every non-NaN bit pattern, including negative
  zero. See [D498](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/02-types.md#current-d498).
- Finalizing a `StringBuilder` can compact its backing storage. On
  Windows, native process groups assign a child to its group before
  execution. See [D179](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/08-runtime.md#current-d179) and [D492](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d492).

## Fixed

- `RetryPolicy.execute` panics before calling the body if the
  attempt limit is nonpositive. Exhausting a positive limit still
  propagates the last typed failure. See the transparent failure forwarding rule in [D325](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/04-effects.md#current-d325).
- The native event-loop driver releases its acknowledgement mutex
  before parking a fiber and keeps cancellation synchronized with
  acknowledgement. Worker-slot cancellation keeps ownership until
  outstanding stop callbacks have finished.

- Derived `Clone` checks nested element bounds and follows transparent
  aliases. Records with the same name in different modules use their
  own clone methods. A cloned string shares its immutable byte buffer.
- Generic newtypes keep their own methods when their payloads have
  identical native representations. Reading or writing `.0` accesses
  the payload directly.
- Constructors and structural comparisons of specialized sums use
  the selected sum's tags, including when another sum has a variant
  with the same name.

- Protocol bounds now check inferred factory results against the required
  method signatures. For example, an integer iterator cannot satisfy
  `Next[str]` even when its type is inferred.

- Handler checking validates the named effect and the operation
  parameter and result types. Native lowering preserves tail exits
  through precomputed handlers.
- Calling a function field through a nested record now uses the concrete
  parameter and result types of the record instance. This also applies
  when a factory returns the record directly to the caller.
- A bare type annotation `Input` on a value record with one effect
  parameter means `Input[()]`. A named literal such as
  `Input { read: db }` can infer `Input[Db]` from the callback where
  the expected type leaves the row open.
- Native specialization preserves imported nominal type identities and
  resolved overloads. Mutable callback arguments and specialized
  in-out calls preserve writes to the original caller's storage.
- Invalid iterator and record indexing forms are rejected during
  checking. Supported fiber-local iterator method calls can use
  proven local receiver storage.

## Added

- String iterators support `join(separator)` in one pass without an
  intermediate collection. Import `std.collections.vec_iter` for
  `items.iter().join(", ")` or `std.collections.vec_lazy` for
  `items.lazy().map(fn(n int) -> str => "${n}").join("/")`. The operation consumes the
  remaining elements in order and returns an empty string for empty input.

- Typed attributes carry compile-time values. Record fields can declare
  defaults, and record families can project fields from another record
  at compile time. Doc comments can appear among attributes. See
  [D520](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/03-syntax.md#current-d520), [D521](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/02-types.md#current-d521) and [D525](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/02-types.md#current-d525).
- `css!` and `html!` produce separate prelude types. Along with
  `js!`, they preserve literal source text for `.source()` and leave
  validation and execution to the consumer.
- Braced closures can follow positional arguments where the selected slot
  accepts a callable. Static packs specialize each position in argument
  order. Named function declarations expose compile-time names and
  attributes. `require_unique` checks library-defined static keys
  before native code generation, including duplicate route-style keys.
  See [D527](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/03-syntax.md#current-d527), [D528](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/03-syntax.md#current-d528) and [D529](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/03-syntax.md#current-d529).
- Function bodies can statically traverse record fields and sum
  variants, including typed reads of instance fields and variant payload
  traversal. These operations apply visibility rules. See [D531](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/02-types.md#current-d531)
  and [D532](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/02-types.md#current-d532).
- `Independent` is a compiler-proved structural bound. Scalars, immutable
  strings and unit qualify, as do tuples, fixed arrays and value records
  whose components qualify. The compiler checks aliases, newtypes and
  substituted generic fields. References, pointers, functions and
  mutable heap state fail the proof even when nested. There are no
  user-defined implementations. `fold_into` is available on Vec
  sequences and the lazy and iterator adapters.

## Known issues

- Derived cloning can produce separate copies of an object reached
  through two fields. If the copy needs to preserve that relationship,
  implement `clone` explicitly and reuse the cloned object in both fields.
- Function metadata requires a statically identifiable declaration.
  Closures, opaque wrappers, factory results and runtime-selected
  functions can still be called through their function types. Pass a
  visible named declaration when a static computation needs metadata.
  [Function metadata rules](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/spec/decisions/03-syntax.md#current-d528)
- Static numeric type properties and the full Nova implementation of
  reflection and serialization are deferred. Runtime `T.reflect()`
  and the current derivation mechanism are available. For JSON sum
  payload fields, `rename` and `as_string` still do not alter the
  encoding. Use an explicit serializer if you need that wire format.
  [Reflection and serialization scope](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/docs/plans/wip/oracle-0.1.20-status.ru.md)
- Named tuple defaults that call functions have known linking and
  effect-checking defects. Evaluate the call at the construction site
  and pass the field explicitly. [Default expression tracking](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/docs/plans/221.1-bug-sweep.md#L3115-L3116)
- Some call paths can accept a function value where a non-function
  argument is expected. Call the function explicitly to pass its result,
  or declare a callable parameter. When checking strict effects, run
  `nova --strict-effects check` directly on the source as well as running
  its tests.
  [Function argument tracking](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/docs/plans/221.1-bug-sweep.md#L2699)
  [Strict checking tracking](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/docs/plans/221.1-bug-sweep.md#L3108)
- A standalone `// EXPECT_TIMEOUT` selects the timeout test category,
  but an executable that reaches its deadline is still reported as a
  failure. `EXPECT_TIMEOUT_MS` keeps the fixture's existing category.
  [Timeout verdict tracking](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/docs/dev/hunts/spec/2026-12-29-d89-timeout.md)
- Previously documented runtime limitations still warrant care,
  including Linux timing flakes, manual registration with
  `NOVA_AUTOARM=0`, and historical scheduler or collector failures.
  Keep incremental collection at the Linux default.
  [Prior limitations](https://github.com/nv-lang/nova/blob/0000000000000000000000000000000000000000/docs/dev/oracle-release-notes-v0.1.19.md#known-issues)

## Artifacts

| Planned target | Archive |
|---|---|
| Linux x86_64 | `nova-oracle-0.1.20-linux-x86_64.tar.gz` |
| Windows x86_64 | `nova-oracle-0.1.20-windows-x86_64.zip` |
| macOS ARM64 | `nova-oracle-0.1.20-macos-arm64.tar.gz` |
| macOS Intel x86_64 | `nova-oracle-0.1.20-macos-x86_64.tar.gz` |
| Source with pinned submodules | `nova-oracle-0.1.20-src.tar.gz` |

When the archives and `SHA256SUMS` are available, place them in one
directory and run `sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.19...oracle-v0.1.20)
