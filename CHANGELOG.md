<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/2.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
The version covers the `nova` command line and its exit codes, the Nova
language, the standard library API, the project file `nova.toml` and the
runtime behaviour of compiled programs. This file follows the Oracle compiler
line (`oracle-vX.Y.Z` tags); the Carina compiler line has its own versions and
[its own changelog](novac/CHANGELOG.md).

## [Unreleased]

## [0.1.20] - 2026-12-31

Oracle 0.1.20 adds typed attributes, compile-time traversal of records
and sum types, and static function packs. Upgrading from 0.1.19 requires
changes to named attribute arguments, native pointer access, some effect
signatures, built-in unwrap calls and folds with mutable accumulators.

### Upgrading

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
- Under [D524](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d524), change named attribute arguments from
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
  declaration defaults, assignments and `#cfg` predicates as written.
  Review the resolved
  revisions in `nova.lock.toml` and use dependencies whose sources pass
  the new checker. Local overrides can hide failures in the lockfile.
- Under [D483](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d483), use `p*.field` or `p*.method()` when the field
  or method belongs to the pointee. Pointer methods such as `p.read()`
  keep their spelling. Check native bindings and pointer
  wrappers for former implicit dereferences.
- Under [D526](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d526), call `.source()` on a `js!` value where your
  code expects `str`. Use the literal form for typed source and adapt
  APIs that should accept `JsCode`, `CssCode` or `HtmlCode`.
- Where a record type is visible, `Name {}` constructs that record.
  Write `Name() {}` to call the function explicitly. Omitted record field
  defaults run at construction and can require effects there. See
  [D521](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d521)
  and [D512](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d512).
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
  Empty input leaves it untouched. See [D38](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d38).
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

  When an unhandled effect is inferred through a private call, an
  exported caller must declare or handle it. Private callers and
  `main` get a warning in the default mode. Strict mode reports an
  error in each case. See
  [D62](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d62).

  Run `nova --strict-effects check path/to/src` with your source path
  and build natively to check the effect contracts and generated code. See [D448](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d448)
  and [D530](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d530).
- A row bound such as `[E forbid Db]` rejects a callback with a
  statically known `Db` effect with `E_EFFECT_ROW_FORBID_BOUND`, both
  when the row is inferred and when it is supplied explicitly. For `run[E forbid Db](f fn() E -> ())`,
  replace `run(db_callback)` or `run[Db](db_callback)` with a callback
  whose row omits `Db`, for example `run(io_callback)` when the work
  requires only `Io`. If the work needs `Db`, move it outside the
  bounded callback and pass the result in. A surrounding handler
  cannot remove the restriction on the callback's row. Use a lexical
  `forbid Db { ... }` block to guard operation execution in its scope.
  See [D493](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d493)
  and [D63](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d63).
- Bring effect names into scope in signatures and `with` headers.
  For example, use `import std.os.{Proc, real_proc}` for
  `with Proc = real_proc()`. Importing the factory alone leaves
  `Proc` out of scope. With a module import such as `import std.os`,
  write `os.Proc`. If you rename an imported effect, use the written
  alias in that file. See [D289](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/07-modules.md#current-d289).
- For `E_HANDLER_VALUE_TYPE` under [D523](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d523), put the
  lambda directly in the `with` header or build an `effect` literal.
  If a binding, parameter or factory carries a reusable handler, give
  it type `Effect[E]` or `Effect[E, IRT]` for the handled effect and
  interrupt result. For example, return `Effect[Fail[int], int]`
  from a factory that produces an `effect Fail[int] { ... }` handler
  that interrupts with an integer, and install it with
  `with Fail[int] = make_handler() { ... }`.
- Replace built-in `Option.unwrap()` and `Result.unwrap()` calls
  reported as `E7320`. Under [D85](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d85), use `match`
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
  through or execute `return`. See [D61](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d61).
- In strict tests that need a real clock, import
  `std.time.duration.{Time, real_time}` and wrap the clock-dependent
  code in `with Time = real_time() { ... }`. A missing handler is
  reported at the call as `E_UNDECLARED_TRANSITIVE_EFFECT`.
  See [D414](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/06-concurrency.md#current-d414).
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
  A `test` root supplies permission for direct and transitive detaches.
  `forbid Detach` still applies there. Remove `with Detach` and
  `effect Detach` forms. For handlers, permission is checked when the
  selected operation is called. See
  [D414](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/06-concurrency.md#current-d414).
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
  integers (`Uint`, `U8` through `U128`) their own arms. Replace the
  removed `Float` arm with `F32 | F64` to keep one branch for floats.
  For code that only needs the bit width, use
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
- If a handler can interrupt with unit, declare its type as
  `Effect[E, ()]`. The shorthand `Effect[E]` means `Effect[E, never]`.
  Keep the interrupt result compatible with the result of the `with` block.
- If a chained method returns a read-only receiver, call the mutating
  method on the original mutable binding or its writable field.

### Removed

- **Breaking:** Oracle rejects the built-in `Option.unwrap()` and
  `Result.unwrap()` methods, including calls through transparent aliases.
  See Upgrading for alternatives and the effects required by `!!`.

### Changed

- In `nova test`, `EXPECT_TIMEOUT_MS` sets the executable's time limit.
  Each native compiler and linker invocation uses `--timeout` in seconds.
  For example, with `--timeout 60` and `EXPECT_TIMEOUT_MS 5000`, a
  14-second compilation leaves the full five seconds for execution.
  Without the marker, the executable also uses `--timeout`.
- Split native test builds use one LTO mode for compilation and linking.
  Release defaults to full LTO with GCC and ThinLTO with Clang.
  Use `NOVA_MULTI_TU_LTO=full` to keep full LTO for split release tests,
  or set it to `none` to disable LTO. Split Dev builds disable LTO.
  [Native build options](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/compiler-codegen/src/test_runner.rs#L421-L447)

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
  deterministic NaN and signed-zero behavior. See [D438](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d438)
  and [D239](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d239).
- Bit-preserving float operations retain NaN payload and quiet/signaling
  bits, with sign changes where required by the operation.
  `normalize_nan()` on `f32` and `f64` returns the canonical positive
  quiet NaN and preserves every non-NaN bit pattern, including negative
  zero. See [D498](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d498).
- Finalizing a `StringBuilder` can compact its backing storage. On
  Windows, native process groups assign a child to its group before
  execution. See [D179](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/08-runtime.md#current-d179) and [D492](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d492).

### Fixed

- If `meta` has type `fn() -> int` and `take` expects an `int`, Oracle now
  rejects `take(meta)` with `E7301`. Use `take(meta())` to pass the
  result. To pass the function itself, declare the parameter as
  `fn() -> int`.
  [Function argument examples](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec_tests/conformance/neg/neg_2659_fn_into_scalar_param.nv)
- A unit interrupt now restores the enclosing handler when control
  leaves a nested `with` block. Oracle also checks the interrupt result
  when the ordinary path returns unit.
  [Nested handler example](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec_tests/conformance/standalone/d87_interrupt_unit_restore.nv)
- Chained calls on mutable values and their fields update the original
  storage. Oracle evaluates the receiver before the method arguments
  and rejects writes through fields of a read-only result.
  [Evaluation order example](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec_tests/conformance/standalone/d488_value_fluent_order.nv)
- A local binding introduced by a pattern takes precedence over an
  imported module of the same name. Member calls resolve on the local
  value, including inside nested matches.
  [Name resolution example](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec_tests/conformance/standalone/d289_match_binding_shadows_module.nv)
- The lint for redundant `consume` bindings in match arms now suggests
  binding directly in the pattern only when ownership transfers
  immediately. This preserves cleanup on early exits.
- Test timeout reports in `--results-file` include separate
  `compile_ms` and `run_ms` values so you can identify the phase
  that used the time budget.
- On Windows, the event-loop driver can use a high-resolution poll
  timer when available. The loop still checks deadlines before it
  runs callbacks. Failed native process launches close their initialized
  loop handles.
  [Windows poll timer](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/compiler-codegen/nova_rt/driver_win_timer.h)
  [Process launch regression](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec_tests/conformance/standalone/process_spawn_fail_handle_leaves_loop.nv)
- Fiber error messages retain their byte length when forwarded, including
  embedded NUL bytes in Nova strings.
  [Fiber error storage](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/compiler-codegen/nova_rt/fibers.h#L3183-L3203)
- Strict-effect checks use the selected declaration for same-named
  functions. The language server shows source effect names in diagnostics,
  hover, method completion and signature help. Type inlays use `[]T`
  for standard vectors and preserve user-defined `Vec` spellings.
  [CLI regression](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/nova-cli/tests/strict_callee.rs)
  [LSP diagnostics and hover](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/nova-lsp/tests/diagnostic_pipeline.rs)
  [LSP type inlays](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/nova-lsp/src/inlay_hints.rs)

- `RetryPolicy.execute` panics before calling the body if the
  attempt limit is nonpositive. Exhausting a positive limit still
  propagates the last typed failure. See the transparent failure forwarding rule in [D325](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/04-effects.md#current-d325).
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

### Added

- Set `NOVA_DEBUG_RUN_DUMP=1` to inspect a failed runtime expectation
  in `nova test`. The runner prints the attempt number, process status,
  elapsed time and captured standard error for that run.
  [Test runner](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/compiler-codegen/src/test_runner.rs#L2708-L2725)
- Put `// TEST_STRICT_EFFECTS` on its own line in the first 30 lines of
  a test entry file to enable strict effects for that compilation.
  [Test marker](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/compiler-codegen/src/test_runner.rs#L173-L180)
- `std.time.duration` exports `real_time()` for explicit `Time`
  handlers. `TypeShape.is_integer()` recognizes signed and unsigned
  integer shapes.
  [Clock handler](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/std/src/time/duration/time_effect.nv#L136-L139)
  [Numeric reflection](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/std/src/reflect.nv#L61-L100)

- String iterators support `join(separator)` in one pass without an
  intermediate collection. Import `std.collections.vec_iter` for
  `items.iter().join(", ")` or `std.collections.vec_lazy` for
  `items.lazy().map(fn(n int) -> str => "${n}").join("/")`. The operation consumes the
  remaining elements in order and returns an empty string for empty input.

- `key in collection` and `key !in collection` evaluate the key first,
  then the collection, once each, and invoke its `contains` method.
  The method must return `bool` and its effects apply at the call. See
  [D519](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d519).
- Captures of value-type `mut` parameters preserve the caller's storage
  when its lifetime and stability can be proved. The checker rejects
  captures of explicit references and unstable projections such as
  elements in a buffer that can move. See
  [D326](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d326).

- Typed attributes carry compile-time values. Record fields can declare
  defaults, and record families can project fields from another record
  at compile time. Doc comments can appear among attributes. See
  [D520](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d520), [D521](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d521) and [D525](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d525).
- `css!` and `html!` produce separate prelude types. Along with
  `js!`, they preserve literal source text for `.source()` and leave
  validation and execution to the consumer.
- Braced closures can follow positional arguments where the selected slot
  accepts a callable. Static packs specialize each position in argument
  order. Named function declarations expose compile-time names and
  attributes. `require_unique` checks static keys for duplicates before native code generation. Use
  it with packs and with sum variants.
  See [D527](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d527), [D528](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d528) and [D529](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d529).
- Function bodies can statically traverse record fields and sum
  variants, including typed reads of instance fields and variant payload
  traversal. These operations apply visibility rules. See [D531](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d531)
  and [D532](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/02-types.md#current-d532).
- `Independent` is a compiler-proved structural bound. Scalars, immutable
  strings and unit qualify, as do tuples, fixed arrays and value records
  whose components qualify. The compiler checks aliases, newtypes and
  substituted generic fields. References, pointers, functions and
  mutable heap state fail the proof even when nested. There are no
  user-defined implementations. `fold_into` is available on Vec
  sequences and the lazy and iterator adapters.

### Known issues

- Derived cloning can produce separate copies of an object reached
  through two fields. If the copy needs to preserve that relationship,
  implement `clone` explicitly and reuse the cloned object in both fields.
- Function metadata requires a statically identifiable declaration.
  Closures, opaque wrappers, factory results and runtime-selected
  functions can still be called through their function types. Pass a
  visible named declaration when a static computation needs metadata.
  [Function metadata rules](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/spec/decisions/03-syntax.md#current-d528)
- Static numeric type properties and the full Nova implementation of
  reflection and serialization are deferred. Runtime `T.reflect()`
  and the current derivation mechanism are available. For JSON sum
  payload fields, `rename` and `as_string` still do not alter the
  encoding. Use an explicit serializer if you need that wire format.
  [Reflection and serialization scope](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/plans/wip/oracle-0.1.20-status.ru.md)
- A function called only from a named tuple field default can be
  missing at link time. Strict effect checking can also miss an `Io`
  requirement in a default. Using `[]int.new()` as a default passes
  `nova check` but can fail during C compilation because Oracle omits
  the `cap` argument. Evaluate the call before constructing the tuple
  and pass the field value explicitly.
  [Default expression tracking](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/plans/221.1-bug-sweep.md#L3115-L3117)
- The `E7301` check for function values passed to non-function
  parameters has yet to be verified across all call forms.
  [Function argument tracking](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/plans/221.1-bug-sweep.md#L2699)
- A passing test can miss a strict effect error. Run
  `nova --strict-effects check` directly on the source as well.
  [Strict checking tracking](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/plans/221.1-bug-sweep.md#L3108)
- A standalone `// EXPECT_TIMEOUT` selects the timeout test category,
  but an executable that reaches its deadline is still reported as a
  failure. `EXPECT_TIMEOUT_MS` keeps the fixture's existing category.
  [Timeout verdict tracking](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/dev/hunts/spec/2026-12-29-d89-timeout.md)
- For mutable protocol parameters, pass the function directly. Storing
  it in a local variable can hide the required parameter mode.
  For [numeric loop bindings](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/plans/221.1-bug-sweep.md#L2843), keep the array element type
  and check the range before narrowing it.
- [Idle diagnostics](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/plans/221.1-bug-sweep.md#L2631) can miss a join whose children remain
  parked. A silent watchdog does not prove that the program is advancing.
- The [NovaUI crash report](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/plans/221.1-bug-sweep.md#L3093) remains unconfirmed. The
  [ORM iterator report](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/plans/221.1-bug-sweep.md#L2935) remains open, although the updated
  ORM example passed native checks on Linux and Windows.
- Previously documented runtime limitations still warrant care,
  including Linux timing flakes, manual registration with
  `NOVA_AUTOARM=0`, and historical scheduler or collector failures.
  Keep incremental collection at the Linux default.
  [Prior limitations](https://github.com/nv-lang/nova/blob/608f9449c6e9e9de4864773bff0054586df9bc3c/docs/dev/oracle-release-notes-v0.1.19.md#known-issues)

[Downloads and verification](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.20).

## [0.1.19] - 2026-12-24

### Removed

- **Breaking:** Replace `nova test --include-slow` with `nova test --slow`.
  For the former `--slow-only` mode, pass only the intended slow files to
  `nova test --full`.
- **Breaking:** Replace `AsSlice[T]` with `Contiguous[T]` and `@as_ptr()`
  with `@ptr()`. Keep `@len()` on custom buffers.

### Changed

- **Breaking:** A `with` block rejects saved functions as handlers. Use an
  inline lambda, a handler literal or an effect value. Keep `interrupt`
  inside the handler operation. Oracle checks mutable captures when a
  function installs an effect parameter across a fiber boundary.
- **Breaking:** Replace `#thread_affine` with `SameThread` in effect rows.
  Use `#thread` for placement, native ownership and module storage.
  Unannotated tasks can migrate between threads.
- **Breaking:** Synchronization attempts return optional guards or permits.
  Release the acquired value. Replace `Once.run()` with `call_once(body)`
  or use `start()` and commit or abort the guard.
- **Breaking:** Oracle checks protocol method signatures, receiver
  mutability and effect rows when converting function values.
- **Breaking:** SIGINT no longer cancels main automatically. Linux applications can opt into managed shutdown. Custom file and process handlers need the additional operations in [Upgrading](docs/dev/oracle-release-notes-v0.1.19.md#upgrading).
- **Breaking:** Consuming methods must discharge receiver ownership. Transfer owned fields before ending ownership explicitly with `consume @`.
- **Breaking:** Concurrent access through wrappers of the same exclusive resource requires proof of isolation or a join. Independent connections can still run in parallel.
- **Breaking:** Import synchronization types explicitly and migrate conditional compilation attributes to dotted predicates.
- `MultiError.fmt_chain()` includes suppressed messages after the primary
  error. Text and JSON reports preserve the order in which handlers failed.
- Oracle evaluates compile-time calls during checking and specializes
  functions that combine constant and runtime parameters.
- Documentation diagnostics flag misplaced and redundant comments.
  Trailing documentation ends at the physical line boundary.
- The standard library exports reflection implementations for primitives
  and containers and serialization support for decimal wrappers.

### Fixed

- Installing a saved function as a handler could corrupt memory. Oracle
  rejects that form before code generation. Two fibers can now install the
  same `Effect[Fail]` value without overwriting each other's handler.
- Replacing the compiler with a different binary of the same size and
  modification time no longer reuses stale generated C.
- `nova test` runs test blocks even when the module also defines `main`.
  A successful program exit no longer hides failed assertions.
- Panic messages retain the forbidden effect's name after unwinding.
- POSIX fiber stacks remain mapped while detached tasks still use them.
- Addresses of escaping local values stay valid after the binding ends.
- A child that sleeps inside a parallel loop launched by a detached task wakes on its worker even when only one worker is available.
- A selectively imported function keeps its identity when a local type has the same original name.
- If the runtime cannot queue an asynchronous file close, it closes the
  descriptor synchronously. This also covers file input handed to a child
  process. A close already accepted by the queue is never retried.
- Types with the same name in different modules can declare the same instance
  method. Calls use the receiver's declaration, including calls directly on
  a variant of a type imported under an alias.
- Calling `contains` directly on an array literal now selects the correct
  method for value records, including records with custom equality.
  Eligible constant literals use static data. Mixed literals evaluate
  each element once from left to right. The compiler uses a stack buffer
  when the representation is supported and the function's 1 KiB budget
  allows it. Other cases keep the usual `Vec` allocation.
- A cancellation requested before `supervised(cancel: token)` skips the
  entire body, including synchronous effects and child launches. Rebinding
  the same cancelled token after the scope exits also skips the body.
- Native builds retain implicit `exit_timeout_ms()` calls and their callees.
- An unimported record type no longer hides a visible nullary variant.
- Ownership checking follows resource results extracted from temporaries.
- A `match` or `if let` with one diverging branch infers the resource type
  from the branch that returns a value. The owner still needs `consume`.
- Callbacks preserve the target protocol's method order when forwarding
  a value through a different compatible protocol.
- Derived serialization handles nested vectors such as `[][]str`.
- With `CallerLoc`, long `requires` and `assert` messages keep the caller
  and the check location. Truncation respects UTF-8 character boundaries.
- Fixed array repetition, spread checks and generic variadic calls now
  preserve element types. A vector annotation can supply the element type
  for `Vec.new()`.
- Mutable captures follow lexical bindings even when a name is reused.
  Functions stored in record fields retain their signatures after destructuring.
- A closed-only `select` arm no longer receives a channel value. The
  scheduler limits consecutive priority handoffs so queued children can run.

### Added

- Oracle packages are available for Apple Silicon and Intel Macs.
- `CancelToken.wait()` waits for a cancellation request without binding a
  scope. Join tasks separately to wait for cleanup.
- Fixed arrays can supply slices to verified non-escaping readers.
  A read-only view borrows the array. A mutable slice binding copies it.
- Select conditional compilation features with `nova check --features tls src/main.nv`.
  The command-line list replaces `NOVA_FEATURES` for this invocation.
  Pass `--features=` to disable inherited features.
- On Linux use `OpenOptions.new().read(true).regular(true).no_follow_final(true).open(path)`
  for child input. Trust parent directories. Without either flag the previous
  open behavior is unchanged. Regular alone follows final links. No-follow
  alone allows directory metadata but rejects special files. Checked opens
  never wait for a FIFO writer. Only the combination is eligible for stdin.
  `ports.stdin(file)` rejects writable, unprotected and virtual handles.
  On `Err(consume rejected)`, inspect `rejected.error` and call
  `rejected.into_file()` to retrieve the file for closing under its original provider.
  Success transfers the file at its logical position. Pass the ports once
  to `Command.start_with` and open a fresh file for another launch.
  Leave the command's stdin mode at its default. The provider borrows
  the ports only for the synchronous launch.
- A `loop` can produce a value, for example
  `ro answer = loop { break 6 * 7 }`. Keep the operand on the same line as
  `break`. Exits from the same loop must agree on a result type. A bare
  `break` yields `()`, and a loop without an exit has type `never`.
  Only the nearest loop receives the result. A resource moves to the
  recipient before remaining scope cleanup runs. Use bare exits in
  `for` and `while`.
- Declare generic inputs and receivers with `gen[T]` or a protocol bound.
  A result such as `-> gen[View]` hides one concrete type per specialization.
  Use `fn []gen[T]` in place of the old `fn [T] []T` receiver prefix.
- Collect block items with `#from_items`, including an explicit builder on a
  protocol requirement. Eligible calls can omit empty parentheses before
  a trailing block. The last parameter must accept a function.
- Embed JavaScript source with `js! { ... }`. The result is a string.
- Use `MainThread` and `SameThread` to state execution requirements.
  Place tasks with `#thread(main)`, `#thread(same)`, `#thread(new)` or
  `#thread(pool)`. Module variables support `#thread(local)` for OS thread
  storage and `#thread(main)` for main-thread access.
- Mark a function with `#thread(new)` to run each invocation on a dedicated
  OS thread. The caller joins the invocation after cleanup. A dedicated
  thread can own its own resources but cannot take over a main-thread handle.

## [0.1.18] - 2026-12-17

### Changed

- **Breaking:** JSON writes exact 64-bit integers by default. Use
  `safe_integers: true` to reject values outside the binary64 safe range.
- **Breaking:** Method results retain read-only types. Copy bytes with
  `text.bytes().clone()` before passing them to a mutable parameter.
- **Breaking:** Cancelled process and PTY waits can exit the scope immediately.
  Move essential cleanup into the scope's cleanup path.
- **Breaking:** Oracle rejects anonymous protocol value parameters, duplicate
  record spreads and incompatible handler interrupt types.
- **Breaking:** Oracle validates every OS name in `#cfg` and rejects disabled
  entry files. See [Upgrading](docs/dev/oracle-release-notes-v0.1.18.md#upgrading).

### Fixed

- A resource returned through a block stays alive for the caller. Discarding
  a tuple cleans up its owned elements.
- Disabled file bodies no longer break imports. Calls used only in pattern
  guards survive linking, and guard expressions receive escape analysis
  and cancellation warnings.
- Fixed mutable pointer inference on read-only arrays, tuple loop shadowing,
  default protocol method selection and selective imports of sum variants.
- Generic method results preserve the selected sum variant. Inline functions
  retain their inferred return type after migration.
- Corrected entry snapshots in postconditions, cross-module timer metrics,
  first-run counts and transitive FFI linking.
- AArch64 release builds use ARMv8-A. Darwin builds use Apple linker options
  and public SDK interfaces for runtime waits.

### Added

- Method calls accept trailing closures such as `people.filter{|p| p.active}`.
  The `migrate_d43` tool previews and applies call syntax changes.
- Conditional compilation accepts dotted OS and feature predicates.
- `JsonValue` implements `Serialize` for use inside records and collections.
  JSON supports decimal string fields and the Nova v1 digest profile.

## [0.1.17] - 2026-12-15

### Changed

- **Breaking:** When scope cancellation interrupts an unmasked wait, both
  owners and children skip the following statements, even inside helpers.
  Register cleanup before waiting.
- **Breaking:** Under `--strict-effects`, typed closures must declare or
  handle their own transitive effects, even with an empty or omitted row.
- **Breaking:** Inline `Fail` handlers must interrupt or diverge on every path.
  A normal return now produces `E_FAIL_HANDLER_RETURN`.
- **Breaking:** The owner handles an escalated child failure once, after
  join and cleanup. See [Upgrading](docs/dev/oracle-release-notes-v0.1.17.md#upgrading).

### Fixed

- Returning a tuple of owned resources transfers cleanup obligations to the
  caller after all elements have been evaluated.
- A `match` inside `interrupt` can bind local names while another arm reads
  a variable with the same name from the enclosing scope.
- Object literals now wrap shorthand fields and named constants in the
  expected sum variant. This also fixes JSON fields after reassignment.
- Typed errors propagated by `!!` now report the payload type in text and JSON.
- String literals containing internal C section markers keep their original bytes.
- Multi-file C builds now recognize preprocessor directives after comments,
  including in programs using `#no_prelude`.
- Record updates can spread the result of a function call. The call runs once.
- Changing field-cache settings now invalidates cached build results.
- Moving a resource to a new `consume` binding now transfers the cleanup
  obligation on the path that takes ownership. The original binding no
  longer releases the resource a second time.
- A local `on_timeout` takes precedence over an outer `Fail` handler.
  Cancelling a nested scope wakes its sleeping owner and restores the
  enclosing handlers before cleanup.
- A supervisor callback failure no longer interrupts the join before
  the scope selects the primary failure.
- TCP writes after a peer disconnect on Windows no longer retry indefinitely.
  Cancelled file opens release discarded descriptors, and directory scans
  release their handles once at end of input or explicit close.
- Borrowing a resource in an effect call keeps cleanup armed.
- Records and sum variants can hold channel endpoints without conflicting
  C declarations. Vector fields retain forward-declared record element types.
- A guarded `Vec[str].contains` can return a Boolean without a false
  `E_LOCK_VIEW_ESCAPE` diagnostic.

### Added

- Integer values now support `checked_to_unix_millis()`. It returns
  `Some(Timestamp)` for Unix milliseconds from −9,223,372,036,854 through
  9,223,372,036,854 inclusive and `None` outside that range.

## [0.1.16] - 2026-12-15

Oracle 0.1.16 (alpha) includes source-incompatible changes under a
[one-time versioning exception](docs/dev/engineering-conventions.md#2-отклонения-от-конвенции-по-описанию-релизов).
Read the [upgrade steps](docs/dev/oracle-release-notes-v0.1.16.md#upgrading)
before updating from 0.1.15.

### Changed

- **Breaking:** When `spawn consume` or `detach consume` transfers mutable
  data, Oracle must prove that the entire mutable graph is isolated.
  The parent loses access through every alias. If a helper's result cannot
  be verified, construct an independent value locally before transferring it.
  The check includes aliases captured by the child and deferred reads in
  the parent. Independent values use `=` for a snapshot and move without it.
- **Breaking:** Ordinary `consume` blocks require an initializer with applicable
  cleanup. Replace a block for plain data with a regular local binding.
- **Breaking:** To wrap a typed value in an unmarked sum, call the variant
  constructor explicitly. This also applies to `throw`, propagation with
  `?` and fallbacks with `??`.

### Fixed

- A transferred resource belongs to the child. The parent no longer runs
  its automatic cleanup after handing it off at fiber launch.
- Nested JSON objects and arrays retain their structure during serialization.
- Generic methods, imported aliases and qualified channel types resolve
  against their declaring module even when a local type has the same name.
  A local `ChanRx` record no longer passes as a standard `select` endpoint.
- Receivers drain accepted messages before reporting a closed `nvchan` channel.
- An uncancelled `Duration.sleep()` waits for at least the requested interval.
- Failed asynchronous TCP connections release their sockets and preserve
  the original error.
- On Windows, MSVC now checks integer overflow using the result's width and
  signedness. Valid arithmetic during process waits and timeouts no longer
  triggers a false overflow panic.
- Large top-level string constants use byte arrays in generated C. This lets
  MSVC compile the standard Unicode tables without error C2026.

### Added

- Sum declarations now accept `#coerce`. Oracle checks for a unique exact
  payload match after substituting generic arguments.
- A known sum target guides inference in nested map and array literals,
  including empty arrays.
- `JsonValue` and `SqlValue` accept typed values through `#coerce` when exactly
  one single-argument variant matches the payload type. Update the compiler
  and standard library together.

## [0.1.15] - 2026-12-14

### Changed

- **Breaking:** Shared records with `ro Mutex` fields now check protected
  state through the resolved lock receiver. Mark fields with
  `#guarded_by(lock_field)` where association cannot be inferred. A protected
  view can cross a function, protocol, generic or module boundary only under
  a checked `#borrow`, `#transfer` or `#isolated` contract; code that lets a
  mutable view outlive its guard must return an independent copy or transfer
  ownership with no reachable mutable alias (D446). Calls through an abstract
  slot without a verified contract no longer grant permission to pass that
  view.
- **Breaking:** A `supervised` body's final expression is evaluated before
  child joins (D414 §4, amendment of 2026-12-11). A cancelled wait in that
  body stops its continuation; typed timeout delivery follows the scoped
  outcome (D442).
- **Breaking:** `runtime.shutdown()` no longer stops and restarts the worker
  pool while a program is running. It reports that the call has no effect;
  the pool stops when `main` exits. Remove calls that rely on a mid-program
  shutdown/reinitialization cycle.
- **Breaking:** For direct users of the select support API,
  `std.concurrency.nvchan` now uses `SelectArms` registration and typed
  `ChanRx`/`ChanTx` methods such as `fire_value`, `probe_send` and
  `leave_select`. `SelectArms.recycle()` now returns `()`. The old
  `SelectRecv`/`SelectSend` probe and leave methods and `select_value`,
  `select_closed`, `select_any` and `select_send` entry points are gone.
  Ordinary `select` expressions keep their source form.
- **Breaking:** Oracle 0.1.15 reports `E_READONLY_COERCE` when a function
  returns the readonly view from `str.bytes()` as `[]u8` (D246). The view
  shares the string's storage, so a mutable result would let callers write
  into the string. Before 0.1.15, this declaration could pass type checking:

  ```nova
  fn payload_bytes(s str) -> []u8 => s.bytes()
  ```

  Return `ro []u8` when callers only need to read the bytes. If callers need
  to modify the result or the API must keep its `[]u8` return type, return
  an independent copy with `.bytes().clone()`.

  ```nova
  fn payload_view(s str) -> ro []u8 => s.bytes()
  fn payload_copy(s str) -> []u8 => s.bytes().clone()
  ```

- When `main` exits, detached tasks have one second by default to finish
  before cancellation. Set `NOVA_EXIT_GRACE_MS` to change this interval.
- Linux disables incremental garbage collection by default.

### Fixed

- A false guard on a single `select` arm no longer consumes or sends a value.
- Mutex handoff prevents two waiters from taking ownership at once.
  `Semaphore.try_acquire()` rechecks a permit count that changed during
  acquisition. A condition variable wait completes after reacquiring the mutex.
- A cancelled barrier action propagates cancellation instead of an unhandled
  `Fail`. Cancelled `OnceCell` and `Lazy` initializers poison the cell.
- Detached bodies evaluate their final expression and share captured mutable
  locals with the parent even inside nested scopes.
- Consumer test runs exclude imported standard library tests. Production
  builds omit test-only helpers.
- Windows compiler launches preserve Unicode toolchain environment paths,
  including temporary directories, when the caller has no console.
- Value-sum `==` and `!=` now use a resolved user `@equal` or `@compare`
  method where one exists, instead of always taking structural equality.
- A cancelled `OnceCell` or `Lazy` initializer no longer leaves other waiters
  waiting on a cell that cannot finish. A completed I/O or process result
  that wins before cancellation retains its result; late cancellation uses
  the same settled outcome across the wait paths.
- Eligible consume parameters, typed closure parameters and consume-scope
  results with a non-container type and an effect-free `@cleanup` now receive
  automatic cleanup on otherwise unconsumed block-body exit paths (D432
  rev-2). Types without such cleanup, including effectful `File` cleanup,
  remain linear; consume receivers are not covered by this rule. A scoped
  typed `Fail` retains its error kind when a child join reports it.
- Imported function type aliases retain the identity of their referenced
  declaration during type checking. Qualified `Option[Payload].None` uses
  the contextual generic payload type in generated C rather than `int`.
  Inline protocol arguments to value-receiver methods now receive the
  expected boxing, avoiding a native C compilation failure.
- A failed process spawn closes its native process handle. Runtime GC roots
  for workers and parked select results remain registered through their
  ownership lifetime, including collection while a select is parked.
- `std.concurrency.nvchan` select now publishes a linked arm's result through
  its typed select frame and removes registrations under the channel lock.
  This closes the unsafe waiter ownership path while retaining one delivery
  across cancellation, timer and close races.
- The native build cache now includes runtime C and header contents in its
  key, including nested headers. Changing the runtime cannot reuse an entry
  produced for a different runtime revision.
- The runtime uses a portable wait for its synchronization diagnostic doors
  on Windows; their previous `nanosleep` call caused an unresolved symbol at
  link time even when the doors were inactive.
- The join idle diagnostic keeps its active wait state with the coroutine,
  including migration and nested resumes, instead of leaving a pointer to a
  coroutine stack in an OS-thread local variable. Its timer follows the
  worker loop. A join that never resumes still has no per-join diagnostic
  tick; that diagnostic limit has not changed.
- A timed `supervised` scope now interrupts a wait that registers after its
  deadline has fired, including a wait inside a nested timed scope. A ready
  result that wins before cancellation keeps its existing priority (D408, V6).

### Added

- `std.runtime.fmt_buf.f64_shortest_decimal` returns the sign, significand
  and decimal exponent of the shortest round-trip representation. It
  preserves negative zero and returns `None` for NaN and infinities.
- `nova bench run --maxprocs N` sets `NOVA_MAXPROCS` for the measured process.
  The default remains one worker; pass a larger number to measure contention.

- Tests can require detached work to finish with `EXPECT_DETACHED_FINISH`;
  a positive exit-grace report then fails the marked test even after exit 0.

## [0.1.14] - 2026-12-11

See [Upgrading](docs/dev/oracle-release-notes-v0.1.14.md#upgrading) for
callback contracts, recursive variants and Linux linker requirements.

### Changed

- **Breaking:** Oracle infers `Exclusive` from captured state and checks
  callbacks at fiber boundaries. Both competitors in `race2` must exclude
  `Exclusive`. The `NOVA_EXCLUSIVE` and `NOVA_FIBER_INDIRECT` switches
  no longer control checking.
- **Breaking:** Supply type arguments for generic protocols in value positions.
  Use a concrete implementation instead of a generic protocol literal.
- **Breaking:** Oracle represents sums by value, including concrete generic instances,
  `Option` payloads and `Vec` elements (D477, D488, D507). Recursive variants
  need explicit `indirect` where their payload would otherwise have infinite
  size. `NOVA_KILL_A4=1` restores the previous representation.
- **Breaking:** The `std.concurrency.nvchan` property setters follow the one-name rule
  (D84, D117): `SelectArms.set_arm_at(i, v)` is the fluent writer
  `arm_at(i, v) -> @` of the reader `arm_at(i)`, and `SelectRecv.set_pos`
  with `SelectSend.set_pos` are `pos(v) -> @`. The old names are gone.
- **Breaking:** Effects in a `forbid` block and in a `#forbid` file attribute are separated
  by a space, not a comma: `forbid Net Fs Db { ... }`, `#forbid Net Fs`
  (D63 amendment). A comma in that list is now a compile error with a hint
  naming the replacement; code written as `forbid Net, Db { ... }` must be
  updated before it builds on 0.1.14.
- Large generated C is split into several translation units compiled in
  parallel by default (plan 209, plan 260 measure 8). `nova test` splits any
  unit over ~2 MB or ~200 top-level functions; `nova build` emits one C unit
  per logical module. `NOVA_MULTI_TU=0` restores the single-`.c` build of
  0.1.13. A unit whose top-level definitions collide is built unsplit, so
  what it reports does not change. Measured on Linux, 20 cores, clang 18.1.3,
  three runs per mode: the conformance mega-CU 22.3 s -> 17.9 s; the full
  `spec_tests` + `std` corpus 113 s -> 129 s; a warm `nova build` of the
  aggregator flagship 2.26 s -> 1.10 s (the per-module emission is cached
  like the single `.c`).
- Experimental per-module builds (plan 297, stage two) scope private C
  declarations to the units that use them and retain separate depfiles
  for each compilation profile. On the Canopus stand a private function
  edit rebuilt 2 of 91 objects instead of 91. Returning to either warm
  profile reused all 91 objects. Ownership checks share a constructor index.
- Atomic updates on `AtomicIntCell` and `AtomicBoolCell` no longer require a
  mutable receiver.
- Literal memory orders passed to `AtomicInt.load` and `AtomicInt.store`
  reuse the existing runtime ABI without allocating.

- The `std.concurrency.nvchan` channel buffer is a lap-numbered MPMC ring
  (Vyukov) with a mutex-free fast path: send and receive proceed without
  the channel mutex when no `select` arms are registered, wakeups go
  through one-shot wake tokens with direct fiber parking, and `select`
  arms force the slow path. Measured on the Selectel stand (paired
  interleaved 2x7 runs, 400,000 values through a 64-slot channel,
  4 producers x 4 consumers): nvchan ~121-125 ms against ~141-173 ms for
  the built-in `Channel` -- 15-30% faster (plan 244, step 3). Freezes
  are not gone: one class is fixed below, another stays open (registry
  221.1, fibers left in DISPATCHED: 3 of 300 runs under load).

### Fixed

- A type alias can use its target's constructors. An alias's own methods and
  constructors take precedence over target members of the same name.
- Explicit method type arguments no longer bypass effect checks. Receiving a
  function through a channel or matching it inside `Option` keeps its signature.
- A `select` with no enabled arms takes its default when present. A parked
  value-only select reports an error when all its channels close.
- Cancelling the first semaphore waiter can unblock queued callers without
  another release. A failed timer setup in `Condvar.wait_for` no longer
  tries to acquire a mutex the caller still owns.
- `nova test`, `nova test-build` and `nova build` keep their temporary files
  in a private directory of their own process, `<16 random hex>-nova_tests`
  under `TMPDIR` (`TEMP` on Windows, `/tmp` by default), mode `0700`. Until
  now it was `/tmp/nova_tests-<pid>`: a predictable name on a shared
  machine, and anything sweeping `/tmp/nova_tests-*` deleted the files of a
  run that was still going, which then failed with `failed to write ...: No
  such file or directory` (registry 221.1 No.2090).
- The temporary root of a run is removed when the command ends, whether it
  passed, failed, hit a test timeout or panicked. It used to stay behind on
  every run, and `--keep-artifacts` keeps it still: on 2026-12-09 938 such
  directories holding 95 GB filled the disk. `--keep-artifacts` now also
  prints the path it kept, `nova: artifacts kept in <root>`, and an ordinary
  `nova build` no longer leaves an empty root. The runner does not touch
  directories it did not create: roots left by earlier versions have to be
  deleted by hand. A process killed outright (`SIGKILL`) still leaves its
  root.
- `nova test` runs a file once per run when the input paths overlap
  (`nova test spec_tests spec_tests/conformance`). Both copies used to run
  in one shared directory, and under `--jobs N` the one that finished first
  removed the directory the other was still compiling into: 4 to 13 tests
  failed per run with `No such file or directory`, a different set each
  time.
- `NOVA_MULTI_TU=1` with `--toolchain=msvc` builds a single C unit instead
  of failing with "multi-TU compile+link is not implemented for the MSVC
  toolchain". The split is an optimisation and is skipped on a toolchain
  that cannot compile several units.
- A split build did not link a program that uses `TimeoutError` or a
  `Supervisor` handler: their `_impl` functions kept `static` in one part
  while `main` landed in another. Every top-level definition the splitter
  routes to a part now loses `static` there.
- A module-level `const` or `ro` read by bare name in the body of an effect
  handler (`with Ask = effect Ask { ask() -> int { k } }`), in a function or
  in a `test` block, is no longer taken for a capture. `nova check` accepted
  it and `nova build` failed in C with `use of undeclared identifier`. Every
  nested body now uses one rule for deciding what is a capture (closure,
  handler and protocol literals, trailing block, `spawn`, `detach`). A
  protocol method body also reads a local of its enclosing function again
  where a module value of the same name exists.
- An optimized runtime no longer pins nothing. `nova_gc_pin`, which keeps
  the lazily installed default effect handler alive (registry 221.1
  No.1420), stores the pointer into an uncollectable cell that nothing in
  the program reads back; `gc.h` declares the allocator with
  `GC_ATTR_MALLOC`, so the `-O2` build of the runtime dropped the store and
  the first collection swept the handler. A program that printed before
  its main fiber (from a module-level `ro` initializer) and printed again
  in `main` then crashed with SIGSEGV in release mode only; the dev build
  kept the store. The store is volatile now. The two `d184_module_ro_*`
  fixtures went from SIGSEGV in both release runs to 0 failures in 5 of 5
  runs, and a new fixture, `gc_pin_default_handler_survives_collect`,
  forces the collection and tells the two builds apart (SIGSEGV in
  release with the plain store, pass with the fix).
- The deferred park-unlock slot no longer loses a pending unlock when a
  fiber changes its OS thread. The slot is thread-local, and a predicate
  park kept its address in a register across its own yield; resumed on
  another worker, it zeroed the previous worker's slot, so a mutex parked
  there was never released and the scope never finished (the residual MPMC
  freeze). Every access now re-reads the address on the current thread, as
  the other fiber-scoped thread-local slots already do. An nvchan-only
  carrier froze 3 of 8 runs before and 0 of 40 after; a carrier on the
  built-in `Channel` alone never had the defect. The full carrier still
  freezes in 3 of 300 runs under load from a second, open defect.
- A sync primitive no longer returns from a wait on a bare wake while the
  fiber's cancel is masked. `Mutex`, `RwLock`, `ReentrantMutex`,
  `Semaphore`, `CountDownLatch`, `Barrier`, `WaitGroup` and `Once` now
  return only when the waiter was really handed off, and a cancelled
  waiter unlinks itself first, so no record of a finished call is left in
  the queue. Before the fix a `Condvar.wait` cancelled during its
  re-acquire returned a `Mutex` guard while still queued and the previous
  owner still held the lock; the next unlock then followed a dead record
  (a probe crashed 60 of 60 times). `fiber_park_until` no longer reports
  the predicate true when a masked cancel ended the park.
- The nvchan parker now waits for the waker to copy its token before
  releasing the hint slot for reuse. A Linux ThreadSanitizer job checks
  fiber parking, MPMC traffic, concurrent select and cancellation.
- An optimized build no longer serves a stale local after a `setjmp`
  landing (registry 221.1 No.691). C leaves a local changed between the
  `setjmp` and the `longjmp` indeterminate unless it is read back through a
  volatile access; at -O2 the value came back from a restored register or a
  cached load. The bookkeeping flags of `defer` and `consume` scopes are
  `volatile`, and every landing pad of the generated C -- defer and consume
  scopes, `with` handlers, the body guard and timeout frame of
  `supervised`, fiber entries -- re-reads each `mut` local still in scope.
  Before the fix a cancelled parked nvchan `select` stayed registered on all
  its arms and the following `recv()` hung (`nvchan_select_cancel` timed out
  in 100 of 100 release runs, now 0 of 100), and a cleanup read values from
  before the body had written them. A release-mode lane,
  `nova-release.yml`, runs the carrier fixtures.
- Fixed a build break the previous fix introduced (registry 221.1 No.691,
  returned through another form). The re-read names the `mut` locals of the C
  function it stands in, and the emitter told one C function from another by
  the indent of its header or by a brace at depth zero. The operations of an
  `effect` handler literal are written while the enclosing factory is still
  open, at the factory's depth, and the indent is reset once before the loop:
  when the first operation's body left the indent raised, every operation
  after it was not recognised as a function, and its landing pads named the
  factory's locals (`use of undeclared identifier 'map'`). Polaris failed to
  build at all: 0 of 50 tests, and the `05-auth` example. A function header
  is now recognised by its shape, whatever the indent and the depth. Polaris
  is 50 passed, 0 failed, 8 skipped without a workaround; the fixture
  `pTBD_nested_fn_landing_scope` carries the form.
- Fixed fiber park/wake synchronization and a worker-slot ownership race
  at fiber exit.
- Fixed nested option patterns losing the concrete generic sum type and
  payload access form.
- The nvchan wake protocol no longer loses wakeups under load: a woken
  parker's cleanup could destroy another parker's live registration (the
  hint slot is now freed only by its owner, with a sticky per-parker wake
  flag in the park predicate), and the wake path no longer takes the
  channel mutex around `notify`. Under an MPMC benchmark at capacity 64
  this froze deterministically before; 24 of 24 runs now complete.
- A `??` coalesce binding in a generic method no longer takes the
  left-hand `Option` type: the checker channel kept the unrecoverable
  type parameter, degenerating `Option[T]` to a bare `Option`.
- A fiber is no longer lost when the time-slice preemption lands inside
  its park commit. `nova_gopark` publishes WAIT and then re-checks the
  completion through the user's predicate, whose safepoints are
  preemption points; a fiber yielded there was retired as parked with
  its wake already consumed and its condition true, so nothing could
  dispatch it. The preemption now declines to yield a fiber in WAIT and
  yields at its next safepoint instead. `park_core_stale_slot_pointer`
  hung in 75 of 1000 release runs under load, now 0 of 1500 in either
  mode; the new `park_core_preempt_in_commit` pins the window
  deterministically.
- A `Once.call_once` body cut short by a cancel no longer re-throws an
  uninitialized message. The registry entry of the fix said the runner
  is not re-thrown, as the barrier action already did; `call_once`
  re-threw `_oc_msg`, which is only set on a panic. Dev passed on a zeroed
  stack slot, release exited with `nova: unhandled Fail:` and a garbage
  message (`once_call_once_body_cancelled`, 20 of 20 runs, now 20 of 20
  passing).

### Added

- Generic functions can propagate callback effects through `[E effects]`.
  Use `forbid Exclusive` on a callback type or `[E forbid Exclusive]` on a
  row parameter to require callbacks safe for execution in another fiber.

## [0.1.13] - 2026-12-06

### Changed

- Generating C no longer copies the full binding table at each scope.
  On Canopus `14061a6` (Selectel, Clang/lld 18.1.3, 14 workers, warm runtime),
  median C generation time fell from 35.71 s to 2.36 s. Total build time
  with an empty module cache fell from 79.16 s to 45.68 s.
  See the [measurement conditions](docs/dev/oracle-release-notes-v0.1.13.md#changed).
- A ready `nvchan` select can transfer a value without registering waiters.
  The selector uses one wake token and stores up to eight arms inline.

### Fixed

- Taking a local's address no longer changes how the compiler passes a
  same-named parameter in a later generic function, fixing native builds
  of code such as `Vec[u8].equal`.
- Separately compiled modules share command-line arguments, panic locations
  and idle diagnostic state. The runtime archive uses the same effect
  storage count as the generated modules.

### Added

- `NOVA_MULTI_TU=1` enables experimental per-module compilation with
  parallel builds and object reuse. Header contents participate in cache
  invalidation. Set `NOVA_MULTI_TU_JOBS` to limit parallelism and
  `NOVA_MULTI_TU_LTO` to choose release link-time optimization.
- `std.runtime.sync.AtomicPtrCell[T]` supports atomic pointer loads, stores,
  swaps and compare-and-exchange operations with explicit memory orders.
- `SelectArms` adds `arm_token` and `rewind`. The send and receive helpers
  add `fire_now` for transfers that can complete immediately.

## [0.1.12] - 2026-12-06

See [Upgrading](docs/dev/oracle-release-notes-v0.1.12.md#upgrading) for
the pointer migration table and diagnostic matching rules.

### Removed

- **Breaking:** Replace `RawMem` bulk functions with the pointer methods
  listed below. Allocation and release APIs remain available.
- **Breaking:** Replace pointer `dist` calls with `offset_from`. User-defined
  methods on other types are unaffected.
- **Breaking:** Built-in scalar `T.try_parse(text)` calls now fail before
  code generation. Use the corresponding string conversion method.

### Changed

- **Breaking:** Each `// nova:expect E_CODE -- reason` comment in the entry
  file must match a separate diagnostic on the following line. Additional
  errors fail the test. File-level markers without pins keep their previous
  matching behavior.
- A mutex guard that stays in its function can use stack storage. Early
  returns still release the lock.
- ASCII case conversion, string concatenation and lossy UTF-8 decoding
  write their result directly into a single owned byte buffer. ASCII case
  conversion still reuses the input when no byte needs changing.
- Unicode normalization avoids temporary scalar arrays for already composed
  starter sequences that can be verified without a buffer. When normalization
  needs a working array, it orders and composes scalars in place. Unicode
  casing creates its output builder only when a character changes (row 2170).
- `StringBuilder` appends strings, characters and repeated text without
  temporary byte views. Prefix and suffix checks compare existing bytes
  directly. These operations need no allocation when capacity is sufficient
  (row 2170).
- Oracle keeps the descriptor of the read-only byte view of a string
  (`s.bytes()`) in a stack slot of the caller when the view does not escape:
  as a direct argument of a call to a declaration that keeps no such
  parameter -- by position or by name -- as a read-only binding read in
  place, in `main`, and as the result of a function read where it does not
  escape. The bytes stay in the source string. A view that is stored, or
  handed to a callable value (a closure, a function parameter), is allocated
  as before (D488; row 2178).

### Fixed

- A channel carrying an `Option` payload now compiles when another type
  embeds the nested option by value.
- Functions without arguments can return records into caller-provided
  storage, including when used as named arguments.
- Oracle checks declared return types for records, tuples and containers.
  Chained calls preserve restrictions on mutation of read-only values.
- The fiber checker recognizes `compare_bytes` as a read, avoiding false
  mutation diagnostics in detached tasks.
- Typed panic propagation retains suppressed diagnostics.
- Raw pointer results from methods on specialized vectors now use the
  concrete element type in generated C, preserving read-only pointers and
  scaling offsets by the element size (row 2173).
- Field and pair literals work with transparent map aliases such as
  `JsonObject`. Field shorthand uses the variable names as string keys and
  preserves insertion order in `IndexMap`.
- The deadline of `supervised(timeout: ...)` or `supervised(deadline: ...)`
  is no longer lost when it fires while the owner runs between two waits of
  the same block, for example right after a mutex hand-off or a notify
  (row 2184). The block now keeps the fired deadline until it exits.
- A `return` from the body of `supervised(cancel: ...)` with an
  already-cancelled token no longer crashes with a segmentation fault: the
  block's exit now waits for the driver's cancel job before the frame goes
  away.
- A panic thrown as a typed value keeps its payload when it crosses a
  fiber, and the failure a `Supervisor` decided on is visible inside its
  `on_child_fail` callback (No.708).
- The checker rejects tuples and unit variants in record value positions,
  and reports one positional arity error per method call (No.2153).
- An unknown method on a primitive and an argument of the wrong type in a
  generic method call are each reported once, not twice.
- `nova check` now refuses `fill_bytes` and `compare_bytes` on an inferred
  pointer to a wider element, such as `mut p = v.ptr()` for a `Vec[int]`.
  Before, only the build refused it.

- The early-deadline timer of `supervised(timeout: ...)` /
  `supervised(deadline: ...)` no longer touches its libuv handle from a
  foreign worker thread: fibers migrate between workers, and the disarm
  issued `uv_timer_stop`/`uv_close` wherever the fiber happened to exit,
  corrupting the owning loop's timer heap (the Canopus hub SIGSEGV class,
  defect 376; the crash then surfaced in unrelated loop operations). The
  teardown is now routed to the owning loop, exactly one `uv_close` is
  issued by the CAS winner, and the libuv-facing half of the timer lives
  in an uncollectable block freed by its own close callback.
- Channel timers decide fire-versus-cancel with an atomic claim instead
  of a plain flag: the `nvchan_after` fire/cancel race could issue
  `uv_close` twice, and cancelling an already-fired timer read freed
  memory; the `Time.after` family had the same non-atomic claim, marked
  "MUST become atomic under M:N" before M:N became the default.
- The `TimerMetrics` counters are atomic under M:N and no longer lose
  increments; the longest-pending gauge uses a CAS max.

### Added

- The pointer signed-difference method is `p.offset_from(q)` (D216 amend
  2026-12-06): `p - q` in elements, order is the sign, and the name forms
  the inverse pair with `p.offset(n)`. The former name `dist` is retracted
  with a hard error on pointer receivers (`E_POINTER_DIST_RENAMED`);
  user-defined `@dist` methods on other types are unaffected.
- Unsafe pointer methods for bulk memory (plan 174.5, D216):
  `p.copy_from(src, n)` copies `n` elements from `src` into `p` (overlap is
  allowed); `copy_from_nonoverlapping` requires ranges that do not overlap.
  `p.copy_to(dst, n)` copies `n` elements from `p` into `dst`, with the same
  two forms. `p.zero_elements(n)` zeroes `n` elements, `p.fill_bytes(v, n)`
  fills `n` bytes with the byte `v`, and `p.compare_bytes(q, n)` compares
  `n` bytes in unsigned order and returns exactly `-1`, `0` or `1`. The
  checker requires an `unsafe` block (`E_UNSAFE_REQUIRED`), a writable
  pointee for the methods that write (`E_POINTER_RO_ASSIGN`), and types
  `fill_bytes` and `compare_bytes` by their pointee
  (`E_PTR_BULK_BYTE_METHOD`): their count is in bytes, so a pointer to a
  wider element is refused.
- Direct fiber parking for Nova code (plan 244, D93 amend 2026-12-06):
  `fiber_wake_token()` returns the current fiber's wake token,
  `fiber_wake(token)` wakes that fiber (a no-op if it is not parked; the
  scheduler latch keeps a wake that races the park), and
  `fiber_park_until(pred, timeout)` parks the fiber until `pred` holds,
  the optional `Duration` deadline passes, or the enclosing scope is
  cancelled. New reference cells `AtomicIntCell` and `AtomicBoolCell`
  keep atomic state inside copyable records: the cell is a handle, so the
  D447 no-copy rule for embedded atomics is not triggered.
- `select` over the Nova-level channels of `std.concurrency.nvchan`
  (`Chan`, `ChanTx`, `ChanRx`; plan 244, phase 2): the `select` statement
  arbitrates ready and blocking receive and send arms, timer channels and
  cancellation, with branch waiters and the arbiter pooled per fiber. All
  arms of one `select` must belong to one channel family: mixing `nvchan`
  channels and the built-in `Channel` is refused by the checker
  (`E_SELECT_CHANNEL_FAMILIES`), and `select` used as a value is refused
  by name (`E_SELECT_VALUE`). The built-in `Channel` keeps its previous
  runtime path.
- `ChanRx.close_after(d)` creates a one-shot timer channel. A losing timer
  arm stops its timer and closes the channel. See the [channel benchmarks
  and limitations](docs/dev/oracle-release-notes-v0.1.12.md#known-issues).

## [0.1.11] - 2026-12-02

Oracle 0.1.11 (alpha) lets network layers finish cleanup before cancellation
reaches the caller. It also fixes a process launch deadlock, rejects malformed
UTF-8 in buffered reads and speeds up rebuilds that check many type declarations.

### Changed

- The compiler indexes type declarations for `consume` checks. It keeps
  the first declaration in module order and rebuilds the index after edits.
  [Compiler comparisons](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/CHANGELOG.md#L35-L42) found matching diagnostics
  across 2,922 sources and byte-identical C output for 822 file pairs.
  On [Canopus](https://github.com/nv-lang/canopus) revision `c4aeb8a6` with
  [`nova-compress`](https://github.com/nv-lang/nova-compress) 0.2.2 on Selectel, median rebuild time over three runs
  per mode fell from 366.05 to 144.56 seconds in dev and from 434.00 to
  145.24 seconds in release. Host load varied.

  In a separate release-mode Clang comparison on [Canopus revision `7f23df4f`](https://github.com/nv-lang/canopus/commit/7f23df4f84065772533c9cfd97aab7205d9361ea),
  the median of three rebuilds after identical edits fell from 420.730 seconds
  with Oracle 0.1.10 to 129.174 seconds with the [0.1.11 candidate](https://github.com/nv-lang/nova/commit/3bd3c07b3ebe54354640962d4cd0c74aba0652dd).
  Clean builds took 462.365 and 130.601 seconds respectively. With no
  source edits, rebuilds took 66.777 and 69.202 seconds.

  On the final source commit, the [Canopus](https://github.com/nv-lang/canopus)
  Linux acceptance run passed front, relay and enrollment checks. All 13 hub
  requests returned HTTP 200. On Windows the isolated hub returned HTTP 200.
- [String operations](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/standalone/str_transform_reuse.nv)
  reuse the input buffer when the bytes stay the same. Examples include
  case conversion, normalization, `repeat(1)`, replacement without a match,
  joining a single string, normalizing an already normalized path and
  encoding a query that needs no escaping. Non-ASCII NFC and NFKC can
  still allocate temporary scalar arrays.
- The [CLI guide](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/guide/nova-cli.md#L466) clarifies the existing
  `nova test --filter` behavior. Match a substring of the path relative to
  the current directory without `.nv`. This applies to explicit files and
  directories. Matching a peer selects its whole folder module. An empty
  selection exits with an error.

### Fixed

- When cancellation interrupts a network wait or sleep, the intermediate
  function can [finish its work and release resources](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/standalone/r2146_layer_cleanup_before_delivery.nv).
  For example, a TLS wrapper can close its TCP stream. The owning
  `supervised`, `spawn` or `detach` body receives cancellation as soon as
  the call returns, before its next operation. Keep cleanup in the wrapper.
  See [D442](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec/decisions/06-concurrency.md#L8425-L8441).
- On POSIX, [launching a process](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2644) during a Boehm garbage collection
  could deadlock and abort the program. The runtime now detaches the
  calling thread from the collector during process runs, spawns and PTY
  launches and reattaches it afterwards.
- [Slice methods](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/slice_recv_method_lastwins/srl_entry.nv)
  resolve by receiver type regardless of import order. With `std.text`
  in scope, `words().join(", ")` on `[]str` works alongside `Path.join`.
  Calling `join` on `[]int` without a matching method produces
  [`E7320`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/neg/slice_join_no_registration_neg.nv).
- [`ReadBuffer.read_char` and `read_str(n)`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/read_char_str.nv)
  reject overlong UTF-8, surrogate encodings and values above U+10FFFF.
  Handle `UnexpectedEnd` for malformed or incomplete input. The cursor
  stays at the start of the read even if a valid prefix precedes the error.
  The count in `read_str(n)` is in Unicode code points. The shared validator
  preserves the two byte conversion policies. `to_str()` reports the first
  invalid byte offset and `to_str_lossy()` replaces each invalid byte with U+FFFD.
- [`Url.encode_query`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/std/src/encoding/url_test.nv) now escapes each
  UTF-8 byte. For example, `é` becomes `%C3%A9` and `😀` becomes
  `%F0%9F%98%80`. A space still becomes `+` and a literal plus becomes `%2B`.

### Added

- Set [`NOVA_WATCHDOG_DUMP_IDLE_SECS`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2630) to a positive integer to
  dump runtime state once when the number of live children in a supervised
  join stays unchanged for that many seconds. Children waiting on I/O count
  as live. The dump includes fiber return addresses on Linux x86-64.
  The option is off by default. Use an external timeout to stop a stalled run.

### Known issues

- [Channel cancellation](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2631) can still interrupt a helper before cleanup.
  A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L389) can outlast its scope deadline.
  No general workaround is known.
- On Linux, [early return from a supervised block](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2574) can leave the
  main thread waiting. Use an external timeout. In a separate nested-scope
  test, [the collector](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2573) aborted after failing to deliver a signal.
  No general workaround is known.
- The [driver loop](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2647) missed a wake-up in one of four 40-minute
  server runs under load on the 0.1.10 candidate. The run continued.
  No fix was verified for this release.
- [Thread pool startup](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L391) can delay the first file or DNS request on
  systems where thread creation is slow. Allow for startup time in deadlines.
- [MSVC process tests](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2611) can report `integer overflow: +` for
  `Command.run()` or supervised timeouts. Use Clang for affected builds.
- A literal `None` for [`on_timeout`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2643) can cause C compilation to
  fail. Pass a named function with the declared return type.
- All eight [`nova-compress` 0.2.2 test modules](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2632) failed in the
  recorded package run. Check cancellation, deadlines and decoding
  before deploying. No general workaround is known.
- [Strict effect checking](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2634) can miss effects in typed closures
  with an empty or omitted effect row. Check their bodies directly.
- A [negative test](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2637) can pass when only one expected error appears.
  Keep one expected diagnostic per file and check its location separately.
  The [`p1857_*` test](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2648) can fail in long checkout paths. Use a
  checkout path shorter than 117 characters.
- A call used as a [record spread](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2638) can fail to compile. Bind the
  result to a local first. A [fixed array result](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2445) passed directly
  to a slice parameter can produce invalid C. Copy the elements into a slice.
- A cached build can ignore [`--no-field-cache`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2639). Set
  `NOVA_CACHE=0` when testing that flag.
- Oracle can miss [type narrowing inside `while x is T`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2564).
  Check the type with `if` inside the loop.
- Passing a [mutable handle to another fiber](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2663) with `consume`
  can leave both fibers able to access it. Pass an independent copy.
  Moving an owned resource between bindings can cause [duplicate cleanup](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2099).
  Consume it through the original binding.
- [Unhandled typed failures](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L1081) can display `<typed err>`. Inspect
  the payload before propagation.
- [`TcpStream.connect_timeout`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec/decisions/08-runtime.md#L9803)
  is specified but unavailable in this version. No equivalent per-call
  timeout is provided.

## [0.1.10] - 2026-12-01

Oracle 0.1.10 (alpha) catches type mismatches that could crash native
programs and keeps deadlines active through the final expression of a
supervised block. When upgrading from 0.1.9, review effect declarations,
array spreads and test filters.

### Upgrading

- Rebuild with the bundled standard library. Under `--strict-effects`,
  declare effects on the closure that uses them. Include effects of calls
  through function values and of implicit cleanup. Add `Net` for socket
  cleanup or `Proc` for process cleanup where needed.
- Match return values and `Ok`, `Err` and `Some` payloads to their declared
  types. For a generic constructor, give the binding a type, for example
  [`mut m HashMap[str, int] = HashMap.new()`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/p2055_generic_ctor_typed_forms.nv).
  Use `u64` for unsigned values above `int.MAX`. Call mutating methods
  through a writable field. Check imports if a path receiver is unknown.
- Move repeated side effects out of array spreads. Budget time for the
  final expression after child tasks finish. Handle timeouts even when
  all children have succeeded.
- Match `nova test --filter` against a substring of the relative path
  without `.nv`. A test's quoted title does not select its file.

### Changed

- **Breaking:** Under [`--strict-effects`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/strict_effects/pos_closure_row_is_its_signature.nv),
  a typed closure with a nonempty effect row is checked against its own
  declaration. Calls through function values, methods and protocol bounds
  contribute their declared effects. An empty row on a function **type**
  sets no minimum requirement on the supplied value. Assigning a compatible
  effectful function no longer produces `E_EFFECT_ERASED_IN_FN_TYPE`.
- **Breaking:** [Implicit cleanup](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2626) now declares `Net` for
  `TcpListener`, `TcpStream`, both TCP halves and `UdpSocket`. It declares
  `Proc` for `Child`, its three standard streams and `PtyChild`. Strict
  checking can reject a caller that omits these effects.
- **Breaking:** [`forbid`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2310) checks calls through function values
  and rejects installing a handler for the forbidden effect. The
  [runtime check](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/r1916_forbid_runtime_barrier.nv) can panic when an
  indirect call performs an effect the compiler could not see. Move
  that operation outside the restricted block.
- **Breaking:** An empty [test filter selection](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/nova-cli/tests/test_filter_empty_selection.rs)
  with `--filter` or `--filter-from` now fails. A matching peer selects
  the whole folder module.
- The [example lockfile](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/examples/nova.lock.toml) pins `http` 0.3.3,
  `tls` 0.3.2, [`polaris`](https://github.com/nv-lang/nova-polaris) 0.2.7 and `compress` 0.2.2.

### Fixed

- **Breaking:** Oracle rejects mismatched [non-primitive returns](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2633)
  including records, arrays, sums and tuples. It checks
  [bare constructor payloads](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2632) in bindings, arguments,
  returns, tail expressions and nested constructors. A mismatch can now
  produce `E7301` before an invalid value reaches native code.
- **Breaking:** [Function compatibility](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/neg/fn_type_protocol_alias_mut_neg.nv)
  checks protocol aliases and mutable parameters. Supply a function that
  accepts the parameter types and mutability promised by the callback.
  A mutating method reached through a [read-only field](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L396) now produces
  `E_READONLY_FIELD`.
- **Breaking:** An [untyped generic constructor](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2645) now reports
  `E_GENERIC_CTOR_UNTYPED`. An unknown [path receiver](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/neg/path_call_unknown_receiver_neg.nv)
  reports `E_UNKNOWN_TYPE`. An integer literal too large for a signed
  parameter reports `E_LIT_OUT_OF_RANGE`. [Overload resolution](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/r2057_wide_int_literal_unsigned.nv)
  skips signed parameters that cannot represent the literal.
- **Breaking:** An [array spread](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/p2148_spread_source_once.nv) evaluates
  its source once, in source order. In `[item(1), ...src(), item(9)]`,
  returning two elements previously called `src()` five times.
- **Breaking:** [`supervised(timeout:)` and `supervised(deadline:)`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2639)
  cover the final expression evaluated after joining children. A blocking
  `recv()` there can now time out. A `Condvar` wait observes cancellation
  of the owning scope.
- **Breaking:** [Cancellation](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2650) can stop the body at an interrupted
  wait even inside a helper. Do not rely on code after that wait for cleanup.
  A request made before a direct wait registers is retained. An
  [early return](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2609) now disarms the scope timer and releases the
  cancellation binding. Timers recheck the [actual deadline](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2545)
  before interrupting a wait.
- [Typed failures](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/m2211_2065_typed_throw_lookup.nv) reach the nearest
  matching handler. A [rethrow](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/m2211_2065_rethrow_from_handler.nv)
  skips the active handler and unrelated error types.
- [Nested joins](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L405) can yield to an enclosing fiber and finish on a
  single worker. A [`consume` binding](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L404) in `spawn` or `detach` takes
  the current loop value. A detached closure that shares a [mutable local](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2648)
  uses the same storage as the parent from the declaration onward.
- [Network waits](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2615) initialize cancellation state before early exits
  from accept, connect, read, write and UDP receive. A [cancelled write](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/m2211_2054_cancel_stalled_write.nv)
  keeps its request alive until libuv finishes with it. The driver now
  checks overdue timers on a one-second tick even when otherwise idle.
- [Same-named types](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L1419) in different modules keep distinct generic
  definitions and variants. Generated signatures use the declaration's
  source file. A [local enum variant](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2638) can select between overloads
  of equal arity. Calls to inherited protocol methods retain their return type.
- A [nested binding](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/rebind_nested_self_init_reads_old_binding.nv)
  reads the previous binding in its initializer. A [`with` result](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/with_trail_let_shadows_stale_name.nv)
  uses the types of its own locals. [String literals](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/n1850_str_literal_for_bytes_param.nv)
  can supply a byte view to imported functions. Equality for
  [optional value records](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/n2061_option_value_record_structural_eq.nv)
  compiles after the record type is defined.
- [JSON serialization](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L406) escapes text in one pass and writes nested
  values and numbers into one buffer. On the recorded 229.7 MB workload,
  serialization time fell from 78.6 to 2.8 seconds with identical output.
- Dev and release builds disable implicit floating-point contraction.
  Use the explicit functions below for a single rounding.
- The manifest reader preserves [multiline arrays in `[ffi]`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/manifest_1055_multi/nova.toml).
  A missing closing bracket produces `W_FFI_ARRAY_UNTERMINATED`.
  [Dependency test files](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2643) no longer enter a consumer's build.
- On Windows, [`Command.run` and `Command.start`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2637) request hidden
  child windows. [MSVC](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2610) accepts file-scope numeric constants
  whose initializers refer to other constants.

### Added

- Import [`std.math.fma.{fma, fma32}`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/std/src/math/fma.nv) for
  fused multiply-add with one rounding on `f64` and `f32` respectively.
  [`StringBuilder.append(u64)`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/std/src/runtime/string_builder.nv)
  formats the full unsigned range, including `18446744073709551615`.
- [`W_LOCK_VERSION_DROPPED`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2605) reports the locked and selected
  versions when the resolver cannot keep a pin. Review the change before
  running `nova update`.
- On Linux, set [`NOVA_DEBUG_TIMEOUT_DUMP=1`](https://github.com/nv-lang/nova/commit/4cb030be3240e2f3f8c4417e3001207af922bd75)
  to include thread states, wait channels and available system call data
  before the runner kills a timed-out test.

### Known issues

- A [POSIX process launch](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2644) during garbage collection can abort
  the program. A [slice method](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2646) can resolve to an unrelated method
  such as `Path.join`. Upgrade to [0.1.11](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.11)
  for both fixes and for [skipped TLS cleanup](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2628) after cancellation.
- A [channel wait](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2631) can still interrupt cleanup. The
  [`compress` 0.2.2 tests](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2632) reported cancellation, deadline and
  decode failures. No general workaround is known.
- [`forbid`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2565) can miss a compile-time warning for transitive calls.
  The runtime check [covers all failure types](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2566) for `forbid Fail[E]`
  and [does not follow work into `blocking`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2567). Check those paths
  directly. Use a statement if a [`forbid` value inside `with`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2568)
  fails to compile.
- A failed [`nova update --precise`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2606) can leave a partial lockfile.
  Restore the previous file before retrying.
- A [`Some` binding](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2620) in a loop inside two nested `spawn` bodies
  can disappear from generated C. No general workaround is known.
- A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L389) can outlast its scope
  deadline. Use an external timeout if the process must finish on time.
- On Linux, [early return from a supervised block](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2574) can leave the
  main thread waiting. Use an external timeout. In a separate nested-scope
  test, [the collector](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2573) aborted after failing to deliver a signal.
  No general workaround is known.
- The [driver loop](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2647) missed a wake-up in one of four 40-minute
  server runs under load on the 0.1.10 candidate. The run continued.
  No fix was verified for this release.
- [Thread pool startup](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L391) can delay the first file or DNS request on
  systems where thread creation is slow. Allow for startup time in deadlines.
- [MSVC process tests](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2611) can report `integer overflow: +` for
  `Command.run()` or supervised timeouts. Use Clang for affected builds.
- A literal `None` for [`on_timeout`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2643) can cause C compilation to
  fail. Pass a named function with the declared return type.
- [Strict effect checking](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2631) can miss effects in typed closures
  with an empty or omitted effect row. Check their bodies directly.
- A [negative test](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2634) can pass when only one expected error appears.
  Keep one expected diagnostic per file and check its location separately.
- A call used as a [record spread](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2635) can fail to compile. Bind the
  result to a local first. A [fixed array result](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2445) passed directly
  to a slice parameter can produce invalid C. Copy the elements into a slice.
- A cached build can ignore [`--no-field-cache`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2636). Set
  `NOVA_CACHE=0` when testing that flag.
- Oracle can miss [type narrowing inside `while x is T`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2564).
  Check the type with `if` inside the loop.
- Passing a [mutable handle to another fiber](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2649) with `consume`
  can leave both fibers able to access it. Pass an independent copy.
  Moving an owned resource between bindings can cause [duplicate cleanup](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2099).
  Consume it through the original binding.
- [Unhandled typed failures](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L1081) can display `<typed err>`. Inspect
  the payload before propagation.
- [`TcpStream.connect_timeout`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec/decisions/08-runtime.md#L9803)
  is specified but unavailable in this version. No equivalent per-call
  timeout is provided.

## [0.1.9] - 2026-11-28

Oracle 0.1.9 (alpha) limits how long a program waits at shutdown when
detached fibers stop finishing. It also reports overdue sleep timers and
rebuilds stale garbage collector libraries on Windows.

### Upgrading

- If your process supervisor sees exit code 70, check stderr for
  `nova: pre-exit orphan drain` and save the following runtime dump.
  A test can finish its assertions and still fail during shutdown.
- Set `NOVA_ORPHAN_DRAIN_GIVEUP_SECS` to a positive number of seconds
  to adjust the wait. Set it to `0` to restore the previous unbounded
  wait. Changing `NOVA_ORPHAN_DRAIN_GRACE_SECS` or
  `NOVA_WATCHDOG_DUMP_SECS` alone does not disable the exit limit.

### Fixed

- **Breaking:** During [shutdown](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/fibers.h#L3287-L3315),
  once local work has finished, the runtime checks how many detached
  fibers remain on other workers. If that count stays nonzero and
  unchanged for 60 seconds by default, the runtime prints the count
  and a [state dump](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/runtime.c#L324-L339)
  to stderr and exits with code 70 (`EX_SOFTWARE`). A change in the count
  restarts the timer. The [shutdown tests](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/spec_tests/conformance/standalone/p2046_orphan_drain_giveup.nv)
  cover a blocked C call and [normal completion with the limit disabled](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/spec_tests/conformance/standalone/p2046_orphan_drain_giveup_disabled.nv). This limit applies only to detached fibers.
  Structured children of `main` retain their existing join behavior.
- After processing queued jobs on return from `uv_run`, the
  [driver](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/driver.c#L207-L220) signals its
  event loop so the next poll recalculates its timeout. A
  [follow-up investigation](https://github.com/nv-lang/nova/commit/e304057d2f42e0cfbfcfc9d2ddbc48ba90dfb0ed)
  traced the reported mid-run stall to slow JSON serialization. The
  original diagnosis of a lost wake-up came from comparing a paused
  process clock with a running clock. The [JSON optimization](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.10)
  shipped in 0.1.10.
- On Windows, the [local fallback build](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/nova-driver-support/src/native_runtime.rs#L911-L918)
  of the Boehm collector now includes `ALL_INTERIOR_POINTERS` and
  `NO_EXECUTE_PERMISSION`, matching the packaged collector for those
  settings. The compiler [checks the build options](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/nova-driver-support/src/native_runtime.rs#L513-L550)
  in `gc-build.defines` before reusing `gc.lib`. A missing or mismatched
  file triggers a rebuild, so the first local build after upgrading
  can take longer. The packaged library requires no manual changes.

### Added

- The [driver](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/driver.c#L291-L313) warns on
  stderr when the earliest armed sleep timer is more than five seconds
  overdue. The warning includes the deadline, current time, delay and
  timer count. It appears at most once every five seconds. The check runs
  on the driver thread between polls, so it cannot report a stall while
  that thread remains blocked in a poll.

### Known issues

- A [detached fiber waiting in a nested scope](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L404) can miss shutdown
  cancellation. Stop long-lived tasks explicitly before leaving `main`.
  A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L389) can also outlast a supervised
  deadline and leave later waits unbounded. Isolate it in a separate scope.
- On POSIX, starting a [child process during garbage collection](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2644)
  can abort the program. [Oracle 0.1.11](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.11)
  fixes this race.
- [`detach consume`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L403) with a mutable loop counter can leave the
  parent loop running indefinitely. Avoid moving the counter into a
  detached task. A [value-producing `parallel for`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv)
  at the end of `supervised` runs after children join. If a child runs
  forever, the loop never starts. Use a statement loop with explicit
  `spawn` calls to start the work before the join.
- A [mutating method](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/neg/r2040_ro_field_mut_method_chain_neg.nv)
  can bypass a read-only field on a mutable receiver. Use a writable
  field when mutation is intended. Calling the same method directly on a
  read-only parameter already produces `E_PARAM_NOT_MUT`.
- Initializing a [`consume` field](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L399) with shorthand such as
  `Sess { g }` can leave cleanup active on the local binding and release
  the resource too early. Transfer it through a consuming parameter.
- A [fixed array](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2443) passed to a slice parameter can produce `E7301`.
  Copy the elements into a slice. A [shadowing initializer](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2540) such
  as `ro x = x + 1` can read zero instead of the outer value. Use a
  different name.
- In [`on_child_fail`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2660),
  reading `err.byte_len()` inside `while err is str` can return zero
  even when the child supplied a message. Narrow with `if err is str`
  before reading it.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L1442) can be ignored, causing missing
  symbols at link time. Keep each array on one line. A [type name](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L1417)
  such as `Slot` can conflict with a private standard library type.
  Rename the user type.
- [Callback checks](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2307) can miss incompatible protocol parameters.
  Match signatures explicitly. [`forbid`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2308) and
  [`--strict-effects`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2309) can miss effects of indirect calls.
  Review callback bodies directly. If [`Time.now()`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2310) produces
  an unknown return type error, import `std.time.duration`.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L1427) can exit successfully with zero tests.
  Check the summary count. [Timing tests](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L384) can fail under heavy
  load. Repeat them on an idle host.
- The [Windows test report](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/CHANGELOG.md#L333-L347) lists twelve
  Clang failures observed on 0.1.7. They were not remeasured for 0.1.9.
  MSVC can reject `p1418_exit_process_immediate` with `C2099`. Use Clang
  for that test.

## [0.1.8] - 2026-11-27

Oracle 0.1.8 (alpha) fixes runaway heap growth on Windows and prevents
a cancelled process launch from terminating the caller's process group
on Linux. Rebuild applications with the 0.1.8 runtime to pick up both fixes.

### Fixed

- On Windows, the collector could retain unreachable objects when a
  worker switched from its native stack to a fiber stack. This affected
  both incremental and full collections. In one [0.1.7 incident](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L394),
  the heap reserved about 93 GB of virtual address space in roughly
  eight minutes before the program ran out of memory.
  The runtime now [registers native stacks](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/fiber_arena_win.c#L705-L752)
  for workers and the event loop thread, including workers that have
  yet to create their first fiber. It [scans those ranges](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/fiber_arena_win.c#L263-L291)
  alongside the main stack and fiber arenas. This preserves roots on
  threads without fibers while avoiding an extra scan by
  `GC_push_all_stacks`. The Linux collector path is unchanged.

  In the [Windows Clang test](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/repro/gc-2036-push-stacks/README.md#L18-L36)
  with 200 fibers and `NOVA_MAXPROCS=8`, the old incremental collector
  setup reached 42.8 GB in 80 seconds. With the fix, the heap stayed
  at about 45 MB over six minutes. A separate [stress test](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/repro/gc-2036-push-stacks/README.md#L37-L50)
  for premature collection completed all 320 runs with the fix.
- On Linux, cancellation could arrive during [`Command.run()`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L115-L125)
  before the operating system assigned a child PID. The runtime could
  then signal the caller's entire process group. It now [defers cancellation](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L243-L251)
  until launch succeeds and the child has a positive PID. A failed
  launch sends no signal to the caller's group.
- On POSIX, [process cleanup](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L655-L704)
  skips signals when the child ID is missing or invalid. If the child
  group has already disappeared, cleanup stops escalating. The
  [pseudoterminal exit handler](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L1651-L1664)
  also skips `waitpid` until it has a valid PID, so it cannot collect
  another child's exit status by mistake.

### Known issues

- Shutdown can [wait indefinitely](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L404) for a detached fiber blocked
  inside a nested scope. Stop long-lived tasks before leaving `main`
  or set an external timeout. [Oracle 0.1.9](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.9)
  adds a limit for stalled shutdowns.
- A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L389) can outlast a supervised
  deadline and leave later waits unbounded. A direct `extern "C"` call
  also occupies its worker. Keep these calls short or isolate them in
  a separate scope.
- On Windows, a [local collector build](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L393) can reuse an outdated
  `gc.lib` after build options change. Use the packaged library through
  `setup-env.ps1`. Oracle 0.1.9 checks the cached build options.
- [`detach consume`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L403) with a mutable loop counter can leave the
  parent loop running indefinitely. Avoid moving the counter into a
  detached task. A [value-producing `parallel for`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv)
  at the end of `supervised` runs after children join. If a child runs
  forever, the loop never starts. Use a statement loop with explicit
  `spawn` calls to start the work before the join.
- A [mutating method](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/neg/r2040_ro_field_mut_method_chain_neg.nv)
  can bypass a read-only field on a mutable receiver. Use a writable
  field when mutation is intended. Calling the same method directly on a
  read-only parameter already produces `E_PARAM_NOT_MUT`.
- Initializing a [`consume` field](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L399) with shorthand such as
  `Sess { g }` can leave cleanup active on the local binding and release
  the resource too early. Transfer it through a consuming parameter.
- A [fixed array](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2438) passed to a slice parameter can produce `E7301`.
  Copy the elements into a slice. A [shadowing initializer](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2535) such
  as `ro x = x + 1` can read zero instead of the outer value. Use a
  different name.
- In [`on_child_fail`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2660),
  reading `err.byte_len()` inside `while err is str` can return zero
  even when the child supplied a message. Narrow with `if err is str`
  before reading it.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1437) can be ignored, causing missing
  symbols at link time. Keep each array on one line. A [type name](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1412)
  such as `Slot` can conflict with a private standard library type.
  Rename the user type.
- [Callback checks](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2302) can miss incompatible protocol parameters.
  Use concrete parameter types and match signatures explicitly. [`forbid`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2303) and
  [`--strict-effects`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2304) can miss effects of indirect calls.
  This version has no runtime barrier for forbidden effects.
  Review callback bodies directly. If [`Time.now()`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2305) produces
  an unknown return type error, import `std.time.duration`.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1422) can exit successfully with zero tests.
  Check the summary count. [Timing tests](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L384) can fail under heavy
  load. Repeat them on an idle host.
- The [Windows test report](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/CHANGELOG.md#L220-L234) lists twelve
  Clang failures observed on 0.1.7. They were not remeasured for 0.1.8.
  MSVC can reject `p1418_exit_process_immediate` with `C2099`. Use Clang
  for that test.

## [0.1.7] - 2026-11-26

Oracle 0.1.7 (alpha) fixes missed wake-ups and early timeouts and
tightens checks on function values. **Use [0.1.8 or later](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.8)**
to avoid two regressions confirmed after publication.

> **Update of 2026-11-28.** On Windows, [unbounded heap growth](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L394)
> can exhaust memory within minutes. On Linux, [cancelling a child
> process during launch](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L398) can terminate the caller's entire
> process group. Rebuild affected programs with the corrected runtime.

### Upgrading

- Replace absolute imports that name individual files with imports of
  their declared modules. For example, change `import std.os.proc`
  to `import std.os`.
- Check callback signatures against the expected function type. Use a
  protocol that supplies every required method. Match the method's
  parameter types, return type and receiver mode. Check that the supplied
  function declares every effect required by the expected type.
- Review zero-argument closures passed to `spawn`. Their bodies now run,
  including any side effects. Synchronize access to shared mutable captures.
- Finish essential work before leaving `main`. To restore the previous
  cancellation schedule for detached tasks, set `NOVA_ORPHAN_EARLY_CANCEL_MS=0`.
- Remove the obsolete switches below from launch scripts. For a state
  dump during a long wait, use `NOVA_WATCHDOG_DUMP_SECS`. Zero disables
  that dump.

### Removed

- **Breaking:** The runtime ignores these diagnostic switches.

  `NOVA_DIAG_791`, `NOVA_DIAG_656`, `NOVA_DIAG_M456`, `NOVA_DIAG_P259`,
  `NOVA_DIAG_P259_DL`, `NOVA_DIAG_ITEM19_R3`, `NOVA_DIAG_DEADLINE_OVERRUN`,
  `NOVA_TRACE_BUSY_YIELD_SLEEP`, `NOVA_GC_PAUSE_DIAG`, `NOVA_GC_SLOT_PROBE`,
  `NOVA_TIMER_METRICS`, `NOVA_WATCHDOG_WORKER` and `NOVA_SPAWN_POOL_DIAG`.

### Changed

- **Breaking:** At shutdown, the runtime now makes an [early cancellation
  request](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/compiler-codegen/nova_rt/fibers.h#L3232-L3251) after one
  second if detached fibers are still running on other workers.
  `NOVA_ORPHAN_EARLY_CANCEL_MS` sets this delay in milliseconds. Zero
  disables the early request. The [periodic retry](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/compiler-codegen/nova_rt/fibers.h#L3286-L3303)
  still defaults to ten seconds without a change in the pending count.
  Setting `NOVA_ORPHAN_DRAIN_GRACE_SECS=0` disables both requests.
  Neither interval sets a hard exit deadline.

### Fixed

#### Compiler

- **Breaking:** An absolute import naming a file inside a module now
  produces [`E_IMPORT_PATH_NOT_MODULE`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/neg/import_path_not_module_neg.nv)
  at the import line. The diagnostic names the module to import.
- **Breaking:** The compiler rejects more incompatible function values
  under [D497](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec/decisions/02-types.md#L20890-L20968). A callback
  cannot require methods that the caller's protocol does not guarantee.
  The check follows embedded protocols and compares receiver modes
  including `mut` and `consume`.

  | Mismatch | Diagnostic |
  |---|---|
  | Method parameter or result | `E_FN_PROTO_METHOD_PARAM_MISMATCH`, `E_FN_PROTO_METHOD_RETURN_MISMATCH` |
  | Receiver mode | `E_FN_PROTO_METHOD_MUT_MISMATCH` |
  | Concrete type required where only a protocol is guaranteed | `E_FN_PROTO_SLOT_CONCRETE_DEMAND` |
  | Required function or protocol method effect missing | `E_FN_EFFECT_ROW_MISSING`, `E_FN_PROTO_METHOD_EFFECT_MISSING` |

  An [empty function type effect row](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/neg/fn_effect_row_neg.nv)
  imposes no minimum. Some closure and generic cases remain unchecked.
- **Breaking:** [`spawn`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2446) invokes zero-argument function values
  and literal closures it previously discarded. Closures inside a spawned
  body can capture outer values. [Mutable captures](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/standalone/spawn_closure_capture_mut_pos.nv)
  share storage with the caller.
- Calling `(h.f)()` works when a field's type is an alias or a newtype
  over a function type, in [heap records](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/standalone/alias_fn_field_call_pos.nv)
  and [value records](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/standalone/value_record_newtype_fn_field_call_pos.nv).
- Array literals passed directly to [sum constructors](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2306) convert
  each element to the payload type. A byte payload constructed from
  `[1, 2, 3]` retains all three values.
- [Shadowing](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2447) a binding with a different type in a branch,
  loop or match arm preserves the outer type when the block ends.

#### Runtime

- A [wake-up](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L381) arriving as a fiber suspends is no longer lost.
  [Multi-arm selects and file operations](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/standalone/park_predicates_complete.nv)
  recheck completion before sleeping. [Sleep callbacks](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L382) no longer
  access state on a released fiber stack.
- [One-shot timers](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L388) use the current clock when armed. Previously,
  after a sleep, a stalled write with a 200 ms timeout could be interrupted
  in as little as 0–2 ms.
- A [supervised deadline](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/standalone/deadline_interrupts_lookup.nv) can interrupt
  the wait for DNS resolution. The caller receives an error immediately.
  The system lookup can finish later and the runtime discards its answer.
- Shutdown cancellation reaches [nested supervised scopes](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/standalone/item19_nested_scopes_exit.nv)
  and wakes [waiters](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec_tests/conformance/standalone/item19_sync_primitives_exit.nv) on mutexes,
  condition variables, semaphores, countdown latches, wait groups,
  barriers, reader-writer locks and `Once`.
- [TCP close](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/compiler-codegen/nova_rt/net.c#L1404-L1495) flushes
  queued writes and drains incoming data until EOF, a 1 MiB limit or a
  300 ms timer. This reduces connection resets that could discard a
  response on Windows. The original Windows test recorded 11 resets
  in 396 runs before the change and none in 396 runs afterwards.
- Under Boehm GC, references to a [closed process pipe](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/compiler-codegen/nova_rt/process.c)
  keep its identity alive. Closing an old reference cannot close a new
  pipe allocated at the same address.
- On Windows, the collector now scans [native stacks](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L385) of runtime
  threads without a fiber arena. A C test observed premature finalization
  in 60 of 60 runs before the change and zero of 60 after it. The scan
  also introduced the heap growth described above.
- The runtime [unregisters a thread](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L386) only if it registered that
  thread explicitly. This avoids unregistering threads already known to
  the collector.

#### Tools

- On timeout, [`nova test`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/nova-driver-support/src/process.rs#L5-L81)
  targets the test's process group on Unix and uses `taskkill /T /F`
  on Windows. After termination it waits up to five seconds to reap
  the direct child.
- On Windows, [local fallback builds](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/nova-driver-support/src/native_runtime.rs#L915-L924)
  of the Boehm collector enable `LARGE_CONFIG` and `NO_MSGBOX_ON_ERROR`.
  This raises the heap section limit and prevents a fatal error dialog
  from blocking unattended builds.

### Known issues

- The Windows heap growth and Linux process cancellation regressions
  described above are [fixed in 0.1.8](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.8).
- An [early return](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L390) can leave a supervised deadline timer active
  or a cancellation token bound. Let the block finish before returning.
  [Thread pool initialization](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L391) can delay the first DNS or file
  request. Allow for startup time when setting deadlines.
- A [blocking file or C operation](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L389) can outlast the deadline and
  leave later waits in the same scope unbounded. A direct `extern "C"`
  call also occupies the worker. Isolate blocking work in its own scope.
- A [detached task](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L404) can still hang at shutdown in a nested join.
  Stop long-lived tasks explicitly. Moving a mutable loop counter into
  [`detach consume`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L403) can leave the loop running indefinitely.
  Avoid moving the counter into the task.
- A [slice `join`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L392) can resolve to `Path.join`. Import `std.text`
  explicitly. If the conflict persists, use [0.1.11](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.11).
- [D496](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/spec/decisions/02-types.md#L20866-L20889) specifies opt-in
  wrapping of typed values in sum variants. The compiler does not yet
  implement that rule. Construct the variant explicitly.
- [Callback checking](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2294) still has gaps for closure literals,
  `never` results, generic parameters and erased types. Use concrete
  signatures. In [`Result.flat_map_err`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2526), explicitly return the
  expected `Result` even if a plain value passes checking.
- A call to an [inherited protocol method](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2455) can fail during C
  generation. Use a direct method declaration where possible.
- A [single-line assignment in a match arm](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2431) can produce
  `E_MATCH_ARM_SEP_MISSING`. Put braces around the assignment.
- A [fixed array](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2430) passed to a slice parameter can produce `E7301`.
  Copy the elements into a slice. A [shadowing initializer](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2527) such
  as `ro x = x + 1` can read zero instead of the outer value. Use a
  different name.
- In [`on_child_fail`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2660),
  reading `err.byte_len()` inside `while err is str` can return zero
  even when the child supplied a message. Narrow with `if err is str`
  before reading it.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L1429) can be ignored, causing missing
  symbols at link time. Keep each array on one line. A [type name](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L1404)
  such as `Slot` can conflict with a private standard library type.
  Rename the user type.
- [`forbid`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2295) and
  [`--strict-effects`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2296) can miss effects of indirect calls.
  This version has no runtime barrier for forbidden effects.
  Review callback bodies directly. If [`Time.now()`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L2297) produces
  an unknown return type error, import `std.time.duration`.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L1414) can exit successfully with zero tests.
  Check the summary count. [Timing tests](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/docs/plans/221.1-bug-sweep.md#L384) can fail under heavy
  load. Repeat them on an idle host.
- The [Windows report](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/CHANGELOG.md#L177-L191) lists twelve Clang
  test failures with no general workaround. MSVC rejects
  `p1418_exit_process_immediate` with `C2099`. Use Clang for that test.

## [0.1.6] - 2026-11-17

Oracle 0.1.6 (alpha) keeps effect handlers and finalizers available when
a fiber resumes on another worker. It also fixes a Windows garbage
collector hang and a missing header in split C builds of tests.

### Fixed

#### Effect handlers and finalizers

- An effect call that suspended for I/O or sleep could resume with
  `unhandled effect Journal.write: no active handler`. Generated code
  now [looks up the handler on the current worker](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/handler_tls_after_migration.nv)
  at each dispatch. This prevents a resumed fiber from using the previous
  worker's empty slot or another fiber's handler.
- [Typed `Fail[E]` handlers](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/src/codegen/emit_c.rs#L31283-L31295)
  now travel with the fiber's saved handlers. Child fibers inherit them,
  and the garbage collector keeps them reachable. The program installs
  the registration function [before worker startup](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/src/codegen/emit_c.rs#L31094-L31104)
  so the main thread and workers register the same types in the same order.
- The runtime uses the current worker's storage for the active supervised
  scope, scheduler slot, error state and failure and interrupt stacks.
  The [runtime audit](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/dev/tls-slot-audit.md#L163-L180) covers
  `spawn`, `detach` and `parallel for`.
- After a [handler suspends](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/handler_iframe_after_migration.nv),
  `interrupt` can still reach the outer `with` block that owns the
  handler. A spawned fiber can take that route only when the target
  frame is on [its own stack](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/nova_rt/effects.c#L249-L258).
  An inherited frame on another stack uses the normal interrupt path.
  Intervening [`defer` blocks](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/nova_rt/effects.c#L276-L310)
  still run before the interrupt propagates.
- [`Application.register_finalizer`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/finalizer_after_migration.nv)
  no longer loses a finalizer registered after a fiber changes workers.
  Even on [a single worker](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/finalizer_after_local_resume.nv),
  resuming a child now preserves the caller's active handler frame and
  finalizer stack. The outer finalizer runs when its block exits.

#### Windows runtime

- The collector could hang while scanning fiber stacks if a suspended
  thread held a C runtime lock. The runtime now reads
  [`NOVA_GC_SLOT_PROBE`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/nova_rt/fiber_arena_win.c#L322-L329)
  before installing the stack scanner. The scanner no longer reads the
  environment or writes debug output while other threads are suspended.

#### Test runner

- With `NOVA_MULTI_TU=1`, [`nova test`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/src/test_runner.rs#L3188-L3203)
  now uses the same path-based name for the shared C header and the
  includes in generated source files. Previously the compiler could
  report a missing `_common.h` before linking, as in the
  [cross-effect throw test](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/repro_cross_effect_throw.nv).

### Known issues

- [Split C builds with MSVC](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/src/test_runner.rs#L410-L421)
  are unsupported. Use `--toolchain clang` or unset `NOVA_MULTI_TU`.
- [Protocol parameters in function types](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2282) can pass checking
  even if a callback requires methods its caller cannot supply. Match
  callback and protocol signatures explicitly.
- [`forbid`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2283) can miss calls through function values.
  [`--strict-effects`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2284) can miss effects of method calls on
  values. Review indirect calls and their declared effects directly.
- A [fixed array returned by a function](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2418) cannot be passed directly
  to a slice parameter. Copy its elements into a new slice.
- [`Time.now()`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2285) can pass checking and fail during code generation
  if its module is missing. Add `import std.time.duration`.
- An [assignment in a match arm](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2419) can produce
  `E_MATCH_ARM_SEP_MISSING` even with one arm per line. Put braces around
  the assignment or separate the arms with commas.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L1417) can be ignored, causing missing
  symbols at link time. Keep each array on one line. If a [user type](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L1392)
  conflicts with an internal standard library name, rename the user type.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L1402) can exit successfully with zero tests.
  Check the summary count. Repeat timing-sensitive failures on an idle host.
- The [0.1.5 test report](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/dev/oracle-release-notes-v0.1.5.md#L62-L78)
  lists inherited failures in display formatting, diagnostic locations,
  backtick output, serialization, string-to-byte conversion and Windows
  child process cleanup. No general workaround is known. For the MSVC
  `C2099` error in `p1418_exit_process_immediate`, use Clang.

## [0.1.5] - 2026-11-16

Oracle 0.1.5 (alpha) catches incompatible array, slice and generic values
before generating C. It also adds a configurable file read buffer and
bundles a static garbage collector on Linux and Windows.

### Upgrading

- When a function expects a slice, copy the elements of a fixed array
  into a new slice. For a four-byte array, use the [tested form](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/tbd1_fixarr_slice_boundary_neg.nv#L17-L25)
  `ro boxed []u8 = [h[0], h[1], h[2], h[3]]`. In the reverse direction,
  check the length and construct the required fixed array explicitly.
- Match the type arguments of generic values to the destination.
  To convert a typed `[]int` to `[]u8`, check each value's range and
  convert the elements explicitly. Spreading the slice does not convert it.
- Review parameter defaults, fallback values and handler results for
  implicit narrowing. Use an explicit cast only when the conversion
  is intended. If tests expect `E_ARG_ELEM_TYPE_MISMATCH` for conflicting
  generic arguments, update them to expect `E7301`.

### Changed

- [`GraphemesIter.count()`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/unicode/graphemes.nv#L158-L165)
  now uses the standard iterator loop. It still counts the remaining
  grapheme clusters without consuming the iterator. The [regression test](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/unicode/graphemes_test.nv)
  counts three clusters in `a👩‍💻b` and then visits all three.

### Fixed

#### Compiler

- **Breaking:** Passing a typed [fixed array to a slice parameter or
  a slice to a fixed-array parameter](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/compiler-codegen/src/types/mod.rs#L23798-L23832)
  now produces `E7301` at the Nova call site. Previously the mismatch
  could reach the C compiler. An array literal can still initialize a
  fixed array directly.
- **Breaking:** The checker rejects [incompatible generic arguments](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/n_user_generic_record_mismatch.nv)
  even when the outer type is the same. For example, a `Box[Dog]`
  cannot supply a `Box[Cat]`. [Typed slices and spreads](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/p1015_mono_reinterpret_positions_neg.nv)
  now produce `E7301` in assignments, calls, record fields and returns
  that would read the source bytes as a different element type.
  Untyped literals can still take their element type from context.
- **Breaking:** [Numeric checks](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/p1014_value_positions_neg.nv#L13-L38)
  catch implicit narrowing in parameter defaults, the right side of
  `??`, effect handler results, variadic arguments and calls with explicit
  type arguments. For example, passing a typed `int` to `pass[u8]`
  can produce `E_IMPLICIT_NARROWING`. [Incompatible records](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/p1014_wrong_record_positions_neg.nv)
  in fallback expressions and handler results produce `E7301`.
- For [generic argument mismatches](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/n_vec_int_to_u32.nv), the earlier
  compatibility check now reports `E7301` in cases previously reported
  as `E_ARG_ELEM_TYPE_MISMATCH`. The affected calls were already invalid.

#### Standard library and builds

- The [`Time` handler](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/time/duration/time_effect.nv#L138-L139)
  explicitly converts both clock readings to `i64` when constructing
  timestamps and monotonic time values.
- The [Unix Clang driver](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/nova-driver-support/src/native_build.rs#L569-L580)
  links the collector after the runtime objects that reference it.
  This fixes unresolved symbols when linking against static `libgc.a`.

### Added

- [`std.fs.read`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/fs/fs.nv#L437-L469) accepts an optional
  `buffer_size` in bytes. The default is 8,192. For example,
  [`read(p, buffer_size: 3)`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/fs/d323_mock_fs_rw_test.nv#L10-L22)
  still returns the entire file. The setting controls the temporary
  buffer, not the result length. Zero or a negative size returns
  `ErrorKind.InvalidInput` before the file is opened. With a nondefault
  size, the reader uses the regular file's length to reserve output
  space when metadata is available.

### Known issues

- A [typed loop variable](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L1376) does not enforce the same narrowing
  checks. With `src []int = [300]`, Oracle accepts `for x u8 in src`.
  Iterate using the original element type and check the range explicitly.
- [Function types with protocol parameters](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2282) can pass checking
  despite incompatible method requirements. Match callback signatures
  explicitly. [`forbid`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2283) and [`--strict-effects`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2284) can miss
  indirect effects. Review function values and method calls directly.
- [`Time.now()`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2285) can pass checking and fail during code generation
  without `import std.time.duration`. Add the import.
- An [assignment in a match arm](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2419) can produce
  `E_MATCH_ARM_SEP_MISSING` even on separate lines. Put braces around
  the assignment or separate the arms with commas.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L1417) can be ignored. Keep each array
  on one line. If a [user type](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L1392) conflicts with an internal standard
  library name, rename the user type.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L1402) can return success when it selects zero
  tests. Check the count in the summary.
- A [fiber that resumes on another worker](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/dev/tls-slot-audit.md#L12-L23)
  can lose its effect handler. Upgrade to [Oracle 0.1.6](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.6)
  or later for the migration fix.
- The [release test report](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/dev/oracle-release-notes-v0.1.5.md#L62-L78)
  lists inherited failures in display formatting, diagnostic locations,
  backtick output, serialization, string-to-byte conversion and Windows
  child process cleanup. Repeat timing-sensitive failures on an idle
  host. For MSVC error `C2099` in `p1418_exit_process_immediate`, use Clang.
- In the source archive, the [Carina shell check](https://github.com/nv-lang/nova/actions/runs/43796149281/job/133079133420)
  reports two generated differences in `shell.tpl.c` after the clock
  conversions. The [independent Carina build](https://github.com/nv-lang/nova/actions/runs/43796149309)
  passed. Use the packaged Oracle binaries to run this release.

## [0.1.4] - 2026-11-11

Oracle 0.1.4 (alpha) fixes how the compiler selects sum constructors
and generates C for types and constants that share a name across modules.
Both desktop archives now include the Oracle compiler.

### Upgrading

- On Windows, update scripts that call `nova-compat.exe` to run
  `nova.exe`. Load the environment with `. .\setup-env.ps1` in PowerShell.
- On Linux, install Clang, CMake, Make and the Boehm GC development
  package (`libgc-dev` on Debian and Ubuntu). Extract the archive and
  run `source ./setup-env.sh` from its root.

### Removed

- **Breaking:** The [Windows ZIP](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L2250) drops `nova-compat.exe`
  and the Carina executable. The Rust-built Oracle CLI ships as `nova.exe`.

### Changed

- The [package sweep](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/scripts/guards/check-packages-sweep.sh)
  requires a successful exit, at least one passing test and zero failures.
  It allows 600 seconds per test and 900 seconds per package.
- In the [refreshed archives](https://github.com/nv-lang/nova/commit/1e02814e2bf28101c271b800002a87f6461f7bab), `GraphemesIter.count()` uses
  a simpler loop. Counting still leaves the iterator available for reuse.

### Fixed

- Passing, storing or returning a [recursive sum](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/spec_tests/conformance/standalone/sum_lift_self_recursive_payload.nv)
  of the expected type preserves the value. The compiler previously
  wrapped it in another variant of the same sum.
- Bare [`Ok`, `Err` and `Some` calls](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/spec_tests/conformance/standalone/variant_by_expect_builtin_sums.nv)
  follow the expected `Result` or `Option` type even when a local sum
  declares the same constructor. A local sum still wins when expected.
- Type inference and C generation agree on the expected sum and check
  the variant name and argument count. [Payload-free variants](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/spec_tests/conformance/standalone/generic_sum_unit_variant_ctor.nv)
  such as `Flag.On` and `On` now work with an expected `Flag[int]`.
- [Qualified constants](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/spec_tests/conformance/standalone/qualified_export_const_collision/qualified_export_const_collision.nv)
  resolve through whole-module imports and aliases. Two modules can
  export `N` and each reference reads the correct value.
- The [C backend](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/compiler-codegen/src/codegen/emit_c.rs#L9705)
  keeps same-named value records such as `Output` distinct across modules,
  preserves fields in record literals and emits dependencies before
  generated types. This also fixes compilation of SQLite FFI code.
- [Value-enum methods](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/compiler-codegen/src/codegen/emit_c.rs#L64788)
  can match on `self` with either a value or pointer receiver.
- The [malloc](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/compiler-codegen/nova_rt/alloc.c) and
  [reference-counted](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/compiler-codegen/nova_rt/alloc_rc.c) runtimes
  now provide the GC pause snapshot function. Both report zero pauses,
  zero total time and zero maximum duration.
- The Linux archive includes the `nova` executable missing from the
  [0.1.3 download](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.3).

### Added

- In the [refreshed archives](https://github.com/nv-lang/nova/commit/1e02814e2bf28101c271b800002a87f6461f7bab), `std.fs.read` accepts an optional
  `buffer_size` in bytes (default 8192). `read(p, buffer_size: 3)` still
  reads the entire file. A nonpositive size returns `ErrorKind.InvalidInput`
  before opening the file.

### Known issues

- Passing a fixed array where a slice is expected can fail during C
  compilation. Copy the elements into a slice explicitly.
  [Oracle 0.1.5](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.5)
  diagnoses this mismatch earlier.
- [Callback and effect checks](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L2282-L2285) can miss incompatible
  protocol callbacks and indirect effects. Review callback signatures
  and effects manually. Import `std.time.duration` when using `Time.now`.
- [Private standard-library types](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L1392) can still collide.
  Keep [FFI array declarations](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L1417) on one line to avoid skipped declarations.
- A [test filter](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L1402) can match zero tests and still exit successfully.
  Check the pass count. A rare missed pipe wake-up can hang a run, so
  use an external timeout for pipe tests.

## [0.1.3] - 2026-11-07

> **Not recommended for installation.** The Linux archive lacks the compiler.
> On Windows, `nova.exe` runs Carina and `nova-compat.exe` runs Oracle.
> [Oracle 0.1.4](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.4)
> ships Oracle as the default compiler on both platforms.

Oracle 0.1.3 routes compiled output through the `Io` effect, adds
line-by-line input and fixes how the compiler resolves ambiguous names
in programs that import multiple modules.

### Upgrading

- With `--strict-effects`, add `Io` to functions that call `print` or
  `println` and propagate the effect to callers until it is handled.
  The default handler writes to standard output. Tests can install
  [`mock_io`](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/std/src/io/d322_io_mock_test.nv) to capture output.
- Give custom types an `@display` implementation or convert them to
  strings before printing. Missing display support now produces
  `E_INTERP_NO_DISPLAY`.
- If you downloaded an earlier build of 0.1.3, verify it against the
  current `SHA256SUMS`. The archives were replaced twice, first to
  correct binaries reporting 0.1.0 and then to fix a build failure
  in `nova-postgres`.

### Changed

- **Breaking:** [`print` and `println`](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/std/src/prelude/runtime.nv#L80-L95)
  now declare `Io`. Each [compiled call](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/print_io_lowering.nv)
  formats all arguments using string interpolation rules and sends
  one write to `Io.write_out`. Characters print as UTF-8.
- [`@` and `@field` outside methods](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/neg/at_shorthand_outside_method_neg.nv)
  now produce `E_SELF_OUTSIDE_METHOD` during type checking. Use an
  explicit receiver when accessing a field outside a method.

### Fixed

- An [`if` expression with a bare `None` branch](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/if_none_option_str_infer.nv)
  inherits the other branch's `Option` type. An unannotated binding
  with `Some("agent-1")` now compiles as `Option[str]`.
- A bare variant name prefers a unique local definition. When
  [two sums in one file](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/variant_owner_same_file_tie.nv) declare
  the same variant, the expected type decides which one to construct.
  This fixes inserting `Complete` events into a typed list in `nova-postgres`.
- Pattern matching and `is` use the operand's declared sum, including
  imported sums and nested `Option` and `Result` payloads. Import order
  could previously make TOML errors match the wrong `UnexpectedEof` tag.
- A [`fail(e)` handler](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/docs/plans/221.1-bug-sweep.md#L2412) receives the error type declared
  by `Fail[E]`. Handlers can now inspect structured errors that the
  generated C previously read as strings.
- The C backend keeps calls to concrete functions distinct from
  same-named generics in other modules. It also emits missing record
  definitions for values used through `Option`, `Result` and generic
  method stubs, and supplies types for saved `@field` values.
- Importing [`std.io`](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/std/src/io/error.nv#L117-L128) through the
  prelude no longer hides a user function named `base`.
- Generated C uses local variables for `consume` bindings, avoiding
  accidental macro substitution in unrelated code.

### Added

- [`io.read_line`](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/std/src/io/core.nv#L186) reads from any `Read`
  implementation. It consumes the first `\n`, omits it from the result
  and returns a final unterminated line at EOF. Both a blank line and
  EOF with no input yield `Ok("")`. Interrupted reads retry automatically.
  Invalid UTF-8 returns `ErrorKind.InvalidData`.
- The [Carina compiler](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/carina_text_backtick_tag.nv) now accepts
  text-only backtick literals and tagged text with a correctly typed
  empty argument list.
- New regression tests cover [chained updates to value records](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/fluent_assign_back.nv),
  [output over 4 KiB](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/output_over_4k_drain.nv) and
  [two-level module imports](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/nested_module_two_levels/driver.nv).
  Release checks now cover [binary versions](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/scripts/guards/check-binary-version.sh)
  and [satellite packages](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/scripts/guards/check-packages-sweep.sh).
  The [Carina workflow](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/.github/workflows/carina-gate.yml)
  checks examples and tracks differences from the bootstrap compiler.

### Known issues

- Same-named value records such as `Output` in different modules can
  still collide in generated C. Give the records distinct names or
  upgrade to [0.1.4](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.4).
- A rare missed wake-up can leave the main fiber waiting on a pipe.
  Use an external timeout for pipe tests.

## [0.1.2] - 2026-11-03

> **Not recommended for installation.** The Linux archive lacks the compiler.
> On Windows, `nova.exe` runs Carina and `nova-compat.exe` runs Oracle.
> [Oracle 0.1.4](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.4)
> ships Oracle as the default compiler on both platforms.

Oracle 0.1.2 fixes shutdown hangs involving child-process pipes and
C compilation failures involving generic types, channels and detached
tasks. A separate race can still leave the main fiber waiting.

### Upgrading

- If you index the result of `str.split` or `str.rsplit`, iterate with
  `for part in text.split(sep)`. Collect the parts into a list first
  if you need indexed access.
- For a generic record literal, write `Holder { id: "a", input: "b" }`.
  The compiler infers the type argument from the fields. Keep
  `Holder[str]` in type annotations.
- Keep external timeouts for programs that communicate through pipes.
  If you set `NOVA_ORPHAN_DRAIN_GRACE_SECS=0`, the runtime skips the
  cancellation retries described below.

### Changed

- Reading `x[i]` on a known type without an `@index` overload now
  produces [`E_NO_INDEX_IMPL`](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/neg/iter_no_index_impl_neg.nv)
  at the expression. Indexing a split iterator could previously cause
  an internal compiler error during C generation.
- Explicit type arguments on a [record literal](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/neg/generic_turbofish_record_lit_neg.nv)
  now trigger `E_GENERIC_TURBOFISH_LIT` with the correct construction
  syntax. Earlier versions reported a missing statement separator.

### Fixed

- When shutdown stalls waiting for detached tasks, the runtime
  [repeats cancellation](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/compiler-codegen/nova_rt/fibers.h#L3276-L3336)
  after each grace period with no change in the pending task count
  (10 seconds by default). This reaches workers that started waiting
  after the first cancellation. The runtime also [wakes blocked workers](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/compiler-codegen/nova_rt/runtime.c#L2690-L2717)
  directly so they can recheck whether a pipe operation finished.
  The [regression test](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/item19_child_pipes_exit.nv) runs 40 child
  processes in succession and checks that the program exits on its own.
- [Generic sums with mixed payloads](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/enum_str_payload_mixed_variants.nv)
  now compile with both qualified and bare constructors. For example,
  `Output[int]` can carry an integer in `Send` and a string in `Log`.
- A protocol method returning `Option[S]` can determine `S` even when
  no argument directly supplies its type. This fixes invalid C in
  generic calls with [record](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/protocol_option_bound_infer_record_state.nv)
  or [sum](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/protocol_option_bound_infer_sum_state.nv) state, including
  calls compiled together from separate test files.
- A [`detach consume` block](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/detach_consume_match_arm_captured_binding.nv)
  in one match arm no longer prevents another arm from capturing the
  same binding. Both alternatives now compile.
- [Channels carrying records, options or results](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/chan_nested_mono_payload.nv)
  now compile. The C backend orders type definitions correctly and
  declares types referenced through pointers before their first use.

### Added

- Set [`NOVA_DIAG_ITEM19_R3=1`](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/compiler-codegen/nova_rt/fibers.h#L845-L860)
  to trace when the main fiber waits and wakes. Events appear on
  standard error with the prefix `[r3]`. Unset the variable to disable
  tracing. Any nonempty value, including `0`, enables it.

### Known issues

- A [scheduler race](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/compiler-codegen/nova_rt/nova_sched.h#L294-L310)
  can still overwrite a wake-up as the main fiber starts waiting.
  A program can hang before reaching shutdown, outside the scope of
  the cancellation fix.
- Constructors without payloads in generic sums can still fail to
  compile. The mixed-payload fix covers constructors with arguments.
- The bundled Carina compiler can stop with an internal error while
  resolving a [synthesized display operation](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/novac/src/sem/channel.nv#L812-L814).
  On Windows, invoke Oracle with `nova-compat.exe` for affected builds.

## [0.1.1] - 2026-11-02

> **Not recommended for installation.** The Linux archive lacks the compiler.
> On Windows, `nova build` selects Carina. [Oracle 0.1.4](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.4)
> ships Oracle as the default compiler on both platforms.

Oracle 0.1.1 fixes incorrect pattern matching and generic type inference,
adds Linux pseudo-terminal support and closes one race in child-process
pipes. Programs using pipes can still hang under load.

### Upgrading

- On Windows, use `nova-compat.exe build` to keep building with Oracle.
  Keep both executables in the same directory. The new driver needs
  the compatibility CLI for commands such as `check` and `test`.
- For Carina builds, provide the pinned compiler ZIP through
  `NOVA_CARINA_SEED_ZIP` or allow the driver to download it.
  [`NOVA_CARINA_SEED_URL`](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/docs/guide/nova-cli.md) overrides the
  download location. The driver still verifies the pinned checksum.
- In tests using `mock_fs`, use `create_dir_all` to create missing
  parent directories, or create the parents before calling `create_dir`.

### Changed

- **Breaking:** The [Windows driver](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-driver/src/main.rs#L85-L128)
  routes `nova.exe build` to Carina. The [Oracle CLI](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-cli/src/main.rs)
  now ships as `nova-compat.exe`. The two compilers support different
  sets of programs.
- [SHA-256](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/crypto/sha256.nv) reuses one table of round
  constants. This reduces repeated work in unoptimized builds, including
  HMAC and PBKDF2 workloads.

### Fixed

- A [bare record variant](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/bare_record_variant_shadowed_by_sum_name.nv)
  keeps its sum type when another module declares a sum with the variant's
  name. This lets the PostgreSQL driver and [Polaris](https://github.com/nv-lang/nova-polaris) use their own `Message` names
  in one program.
- [Qualified variant patterns and literals](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/qualified_record_variant_vs_record_name.nv)
  use the owning sum even when a record has the same name. The generated
  code checks the variant tag and reads the correct payload fields.
- [Nested generic patterns](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/nested_generic_pattern_opt_payload.nv)
  such as `Some(Answer(reply))` now bind the actual payload. Previously
  `reply` could be null even when the match succeeded.
- [Record pattern bindings](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/text_import_pattern_bind.nv) keep their
  field types when a neighboring module imports a name such as `text`.
  [Retry logic](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/concurrency/retry.nv) now compares durations
  through public methods, avoiding access to a private field.
- [Protocol bounds](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/generic_protocol_bound_inference.nv) now supply
  type arguments when inferring a local binding such as
  `ro r = run_once(...)`. Keep explicit arguments when the inputs
  leave the type undetermined.
- A `for` loop can iterate directly over array literals containing
  [enum variants](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/for_in_enum_literal_pin/main.nv),
  [records](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/for_in_record_list_literal_pin/main.nv)
  or [nested arrays](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/for_in_list_of_lists_pin/main.nv).
- A [`match` expression](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/match_record_literal_arg.nv) can inspect
  a call containing record literals, including records inside arrays.
  The parser also accepts `if` expressions as call arguments.
- [Nested modules](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/nested_module_two_levels_pos.nv) can again declare
  their full package path. When compiling [embedded files](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/leak_ab_embed_import.nv),
  parameters in neighboring tests no longer change how the compiler
  resolves array element fields.
- In the [mock filesystem](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/fs/d323_dir_ops_test.nv),
  `create_dir` now returns `NotFound` for a missing parent.
  `create_dir_all` creates every directory along the path.
- [Pipe callbacks](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/compiler-codegen/nova_rt/process.c#L410-L435)
  clear the completed operation's registration before reporting completion.
  A late callback could previously erase the next operation's wake-up.

### Added

- On Linux, [`Command.start_pty`](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/os/pty.nv#L44-L60)
  starts a child with a controlling terminal. Programs can exchange
  terminal input and output, resize the terminal and send Ctrl-C.
  Windows continues to use ConPTY. The macOS path remains unverified.
- [`std.os.host_os()`](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/os/os.nv#L61-L64) reports the platform
  the running program was built for (`windows`, `linux`, `macos` or
  `unknown`). Selecting a compilation target leaves this value unchanged.
- The [Carina driver](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-driver/src/program.rs) stages multiple
  modules and external dependencies, resolves imports within the current
  package and copies [embedded assets](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-driver/src/embed_stage.rs).
  `NOVA_TARGET_OS` controls source file selection, with the host as default.
- The Carina compiler in the source tree adds [target-specific functions](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/cfg_target_os_item.nv),
  [simple scalar C declarations](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/novac/fixtures/extern_decl/pos_1.nv)
  and [anonymous record constructors](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/novac/fixtures/anon_ctor/pos_1.nv)
  whose type follows from context. The Windows driver uses a separately
  pinned compiler build.
- The inactive [Carina build path](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-cli/src/carina_build.rs#L368-L388)
  in the compatibility CLI accepts `NOVA_WORKSPACE_ROOT`. The standalone
  Windows driver uses its own workspace discovery.

### Known issues

- Shutdown can still stall while workers wait on child-process pipes.
  Keep external timeouts. [Oracle 0.1.2](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.2)
  adds cancellation retries. A separate main-fiber wake-up race remains.
- Indexing the iterator returned by `str.split` can pass type checking
  and fail during C generation. Iterate with `for part in text.split(sep)`.
- Reassigning a `mut` parameter of a heap type only rebinds the local
  name. Return the replacement value and assign it in the caller.

## [0.1.0] - 2026-10-11

Oracle 0.1.0 is the first public alpha of Nova's Rust-based compiler.
It translates Nova to C and uses a system C compiler to build native
programs. Both x86_64 binary archives include the compiler and language
server. Syntax, library APIs and command-line options may change.

### Added

- **Types and modules.** Nova supports generic records, sum types,
  pattern matching and protocols declared through `#impl`. Peer files
  in a directory can share a module. The compiler detects import cycles.
  The [language tour](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/language-tour.md) includes runnable
  examples. Numeric match arms must agree on a type when there is no
  expected result type. An in-range integer literal can adopt the
  other arm's type.
- **Effects.** Exported functions declare direct effects such as `Net`,
  `Time` and `Fail`. Private functions can infer direct effects.
  A `with` block can replace a handler for a test. Handlers declare
  operation signatures, and `#default_handler` supplies a default
  implementation for effects that opt in. Files can prohibit capabilities
  with `#forbid`.
- **Contracts.** The compiler attempts to prove preconditions,
  postconditions and record invariants. Unproven conditions remain
  runtime checks even in release builds. The default solver handles
  simple expressions. For [Z3 verification](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/z3-setup.md),
  build with `--features z3-backend` and set `NOVA_SMT_BACKEND=z3`.
- **Resource management.** Boehm GC manages memory by default.
  `defer` blocks run in reverse order on scope exit. A live, named
  `consume x = ...` binding with `@cleanup` gets automatic cleanup,
  including for files, buffered writers, sockets and semaphore permits.
  Other binding forms and types without this method still require
  explicit consumption. Cleanup effects enter the enclosing function’s signature.
- **Concurrency.** [Structured concurrency](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/structured-concurrency.md)
  includes `spawn`, supervised scopes with deadlines, `parallel for`,
  channels and `select`. Fibers share a pool of worker threads with
  work stealing and per-worker libuv event loops.
  `Semaphore.try_acquire_permit()` returns an optional permit without
  blocking. The runtime also includes fixes for detached fibers accessing
  a parent stack after return and for listener lifetime when a cancelled
  `accept()` is retried.
- **Standard library.** The [library](https://github.com/nv-lang/nova/tree/eee6eae882a46861d70e5eae48648d8a643c8901/std/src) covers collections,
  iterators, Unicode text, files, processes, networking, clocks, JSON,
  checksums and test handlers. JSON record attributes support renaming,
  aliases, defaults and conditional omission. Unknown fields are
  rejected unless the record opts in with `#serde(allow_unknown)`.
- **Diagnostics.** Uncaught errors report the throw site and up to
  16 propagation sites reached through `?`. Set `NOVA_PANIC_FORMAT=json`
  for machine-readable diagnostics.
- **Development tools.** The [CLI](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/nova-cli.md) provides
  `nova check`, `nova lint`, `nova build`, `nova test` and `nova bench`.
  Tests support filtering, retries and JSON or JUnit reports.
  `nova doc` generates Markdown or JSON, checks links and runs documentation
  examples. `nova doc-query` searches the JSON output. `nova-lsp` provides
  diagnostics, hover information and symbol lookup.
- **Packages.** `nova add` and `nova update` manage dependencies and
  the lockfile. `nova info` reports effects exposed by a package's public
  API. The [examples lockfile](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/examples/nova.lock.toml) pins the
  following separately released packages. They are outside the bundled
  standard library and have their own compatibility limits.

| Package | Scope at the pinned revision |
|---|---|
| [http 0.2.1](https://github.com/nv-lang/nova-http/tree/5505f31c4ef814ac9f9fdb111878a67aa170c5df) | HTTP/1.1 client, URL validation, cookies and typed JSON bodies |
| [tls 0.2.1](https://github.com/nv-lang/nova-tls/tree/01d323b6423d69fd5c54216667134313033f8644) | mbedTLS client and server streams, including mutual TLS. Trust-store support varies by platform. |
| [compress 0.1.3](https://github.com/nv-lang/nova-compress/tree/c4c387fdf145280b7253ede7bf992fe6fbb35359) | Deflate, gzip and zlib encoding and decoding, plus Brotli decoding |
| [socks 0.1.3](https://github.com/nv-lang/nova-socks/tree/9d44e5d5353e3d4094b17a29eb242f3fea7aef1d) | SOCKS5 CONNECT client for IPv4 and domain names. Set an external handshake timeout. |
| [Polaris 0.2.4](https://github.com/nv-lang/nova-polaris/tree/24f9d1757868e0d682217606c7c8fdf0e5037881) | HTTP server framework, routing, middleware, authentication and WebSocket support. Typed extractor coverage remains incomplete. |

### Known issues

- By default, undeclared transitive capability effects can pass without
  a warning. Experimental `--strict-effects` rejects them with
  `E_UNDECLARED_TRANSITIVE_EFFECT`. Errors through `Fail` have stricter
  checks. In this version [`print` and `println`](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/std/src/prelude/runtime.nv)
  bypass `Io` handlers. [Oracle 0.1.3](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.3)
  routes them through `Io`.
- Garbage collection pauses all workers. The compiler checks mutable
  captures in fibers and handlers, but can miss closures stored in
  collections or records and calls through multiple named functions.
  Use atomics, mutexes or channels for shared mutable state.
- A vector literal such as `[7, 8]` has length 2 and capacity 8.
  The [type specification](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/spec/decisions/02-types.md) calls for
  capacity 2. Use the length to determine how many elements are present.
- JSON derive does not synthesize `flatten`. Record field attributes
  have limited support inside sum variants.
- Under load, child-process pipes can hang. Keep an external timeout.
  [0.1.1](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.1)
  fixes a callback race and [0.1.2](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.2)
  improves cancellation during shutdown.
- [Oracle 0.1.1](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.1)
  also fixes incorrect payloads in nested generic patterns, collisions
  between record and variant names, and missing parent directories
  in the mock filesystem.

[Unreleased]: https://github.com/nv-lang/nova/compare/oracle-v0.1.20...HEAD
[0.1.20]: https://github.com/nv-lang/nova/compare/oracle-v0.1.19...oracle-v0.1.20
[0.1.19]: https://github.com/nv-lang/nova/compare/oracle-v0.1.18...oracle-v0.1.19
[0.1.18]: https://github.com/nv-lang/nova/compare/oracle-v0.1.17...oracle-v0.1.18
[0.1.17]: https://github.com/nv-lang/nova/compare/oracle-v0.1.16...oracle-v0.1.17
[0.1.16]: https://github.com/nv-lang/nova/compare/oracle-v0.1.15...oracle-v0.1.16
[0.1.15]: https://github.com/nv-lang/nova/compare/oracle-v0.1.14...oracle-v0.1.15
[0.1.14]: https://github.com/nv-lang/nova/compare/oracle-v0.1.13...oracle-v0.1.14
[0.1.13]: https://github.com/nv-lang/nova/compare/oracle-v0.1.12...oracle-v0.1.13
[0.1.12]: https://github.com/nv-lang/nova/compare/oracle-v0.1.11...oracle-v0.1.12
[0.1.11]: https://github.com/nv-lang/nova/compare/oracle-v0.1.10...oracle-v0.1.11
[0.1.10]: https://github.com/nv-lang/nova/compare/oracle-v0.1.9...oracle-v0.1.10
[0.1.9]: https://github.com/nv-lang/nova/compare/oracle-v0.1.8...oracle-v0.1.9
[0.1.8]: https://github.com/nv-lang/nova/compare/oracle-v0.1.7...oracle-v0.1.8
[0.1.7]: https://github.com/nv-lang/nova/compare/oracle-v0.1.6...oracle-v0.1.7
[0.1.6]: https://github.com/nv-lang/nova/compare/oracle-v0.1.5...oracle-v0.1.6
[0.1.5]: https://github.com/nv-lang/nova/compare/oracle-v0.1.4...oracle-v0.1.5
[0.1.4]: https://github.com/nv-lang/nova/compare/oracle-v0.1.3...oracle-v0.1.4
[0.1.3]: https://github.com/nv-lang/nova/compare/oracle-v0.1.2...oracle-v0.1.3
[0.1.2]: https://github.com/nv-lang/nova/compare/oracle-v0.1.1...oracle-v0.1.2
[0.1.1]: https://github.com/nv-lang/nova/compare/oracle-v0.1.0...oracle-v0.1.1
[0.1.0]: https://github.com/nv-lang/nova/tree/oracle-v0.1.0
