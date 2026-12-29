<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.10 (alpha)

Oracle 0.1.10 (alpha) catches type mismatches that could crash native
programs and keeps deadlines active through the final expression of a
supervised block. When upgrading from 0.1.9, review effect declarations,
array spreads and test filters.

## Upgrading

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

## Changed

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

## Fixed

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

## Added

- Import [`std.math.fma.{fma, fma32}`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/std/src/math/fma.nv) for
  fused multiply-add with one rounding on `f64` and `f32` respectively.
  [`StringBuilder.append(u64)`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/std/src/runtime/string_builder.nv)
  formats the full unsigned range, including `18446744073709551615`.
- [`W_LOCK_VERSION_DROPPED`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2605) reports the locked and selected
  versions when the resolver cannot keep a pin. Review the change before
  running `nova update`.
- On Linux, set [`NOVA_DEBUG_TIMEOUT_DUMP=1`](https://github.com/nv-lang/nova/commit/4cb030be3240e2f3f8c4417e3001207af922bd75 "2026-12-01 — runner: a snapshot of the threads of a timed-out test, taken before the kill (registry 221.1 No.2133)")
  to include thread states, wait channels and available system call data
  before the runner kills a timed-out test.

## Known issues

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

## Artifacts

| Target | Archive |
|---|---|
| Linux x86_64 | `nova-oracle-0.1.10-linux-x86_64.tar.gz` |
| Windows x86_64 | `nova-oracle-0.1.10-windows-x86_64.zip` |
| Source | `nova-oracle-0.1.10-src.tar.gz` |

See the [source commit](https://github.com/nv-lang/nova/commit/fd75b53e641ba805df03b049a347415101395dcf "2026-12-01 — registry: row 2161 closed by its fix; the release notes name the supervised deadline over the tail expression"). Download all three archives and
`SHA256SUMS` to the same directory and run `sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.9...oracle-v0.1.10)
