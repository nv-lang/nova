<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.13 (alpha)

Oracle 0.1.13 reduces the time spent generating C and adds an experimental
build mode that reuses compiled modules after an edit. Single-unit builds
remain the default. This release also speeds up ready `select` arms on
`std.concurrency.nvchan` channels and adds atomic operations on typed pointers.

## Changed

- The compiler records changes to local bindings as it enters and leaves
  scopes. It no longer copies the entire binding table at each scope.
  All 930 generated C files in the [conformance comparison](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/297-per-module-cu.md#L111-L118)
  matched byte for byte.
- On [Canopus](https://github.com/nv-lang/canopus) revision `14061a6`,
  median C generation time fell from 35.71 s to 2.36 s across three runs.
  With an empty module cache, total build time fell from 79.16 s to
  45.68 s. After a buffer-size edit, the build took 42.63 s and reused
  89 of 90 objects. The [measurements](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/297-per-module-cu.md#L121-L136)
  used Selectel, Clang and lld 18.1.3, 14 workers and a warm runtime
  archive. They compare builds before and after the scope optimization.
  In the release checks, both build modes passed the hub smoke test and
  all five runs of the same application regression scenario.
- A ready `select` over `std.concurrency.nvchan` can transfer a value
  without registering waiters. If no arm is ready, the second pass checks
  the arms in the same order and registers waiters. Up to eight arms fit
  in the inline list. The selector records one wake token per operation.
- In [paired channel benchmarks](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/244-channel-in-nova.md#L1019-L1028)
  on Selectel with Clang in release mode, 100,000 ready two-arm selects
  took about 16.5 ms, down from 17.6 ms. For 20,000 parked selects,
  the ratio of `nvchan` time to built-in channel time fell from about
  1.20 to 1.13.

## Fixed

- Taking the address of a local variable could change how the compiler
  treated an unrelated parameter with the same name in a generic function.
  This could cause a native compilation error in
  [`Vec[u8].equal`](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/spec_tests/conformance/standalone/mono_promoted_local_scope.nv).
  Each generated function now tracks its own address-taken locals.
- Separately compiled modules now see the same command-line arguments,
  panic locations and per-thread idle diagnostics. Previously each
  translation unit could have a private copy of that runtime state.
- Per-module builds use the effect storage count from the shared header
  when selecting the [runtime archive](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/nova-driver-support/src/native_runtime.rs).
  This keeps the runtime and generated modules on the same memory layout.

## Added

- Try [per-module compilation](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/spec/decisions/09-tooling.md#current-d506)
  with `NOVA_MULTI_TU=1 nova build src/main.nv --toolchain clang` in a
  POSIX shell. Files belonging to one logical module share a C translation
  unit. Oracle compiles the units in parallel and links them together.
  Unset `NOVA_MULTI_TU` to return to the default.
- The module cache reuses an object when the generated C, compiler,
  flags and header inputs match. [Changing a header](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/nova-cli/tests/module_object_header.rs#L64-L89)
  invalidates dependent objects even if the timestamp stays the same.
  Unchanged generated files keep their timestamps. The build reports how
  many module objects it reused. `--keep-artifacts` bypasses this cache.
- Set [`NOVA_MULTI_TU_JOBS`](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/compiler-codegen/src/test_runner.rs#L403-L430)
  to a positive worker count. By default Oracle uses the available
  parallelism. For release builds, `NOVA_MULTI_TU_LTO` accepts `thin`,
  `full`, `none` or `off`. Clang defaults to ThinLTO. GCC uses full LTO
  when ThinLTO is selected.
- [`AtomicPtrCell[T]`](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/std/src/runtime/sync.nv#L2841-L2869) in
  `std.runtime.sync` stores a typed pointer. Use `load`, `store`, `swap`
  and `compare_exchange` with explicit memory orders. `swap` returns the
  previous pointer. `compare_exchange` returns whether the replacement
  succeeded. See the [pointer example](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/spec_tests/conformance/standalone/fiber_park_until.nv#L80-L92).
- The [channel select helpers](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/std/src/concurrency/nvchan.nv#L396-L409)
  include `SelectArms.arm_token()` and `SelectArms.rewind()`.
  `SelectRecv.fire_now()` and `SelectSend.fire_now()` attempt a transfer
  without registering a waiter. Ordinary `select` syntax is unchanged.

## Known issues

### Builds and performance

- [MSVC](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/compiler-codegen/src/test_runner.rs#L478-L488) cannot link
  per-module builds in this version. Use `--toolchain clang` or unset
  `NOVA_MULTI_TU`.
- In the original per-module test, a rebuild after a marker edit produced
  a binary 40 bytes larger than a clean build of the same sources.
  For byte comparisons use clean builds or the single-unit mode.
  [The determinism guarantee](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/spec/decisions/09-tooling.md#L4180-L4194)
  covers generated C and headers.
- The [ready path](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/244-channel-in-nova.md#L1019-L1028)
  still took about five times as long as the built-in `Channel` in the
  two-arm benchmark above (16.5 ms versus 3.3 ms). Consider the built-in
  channel when ready selects dominate.
- A warm build can ignore [`--no-field-cache`](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2639).
  Set `NOVA_CACHE=0` when testing that switch.
- [MSVC process waits](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2611) can report a false integer overflow.
  Use Clang for affected builds.

### Checking and runtime behavior

- An unhandled [typed error](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L1081) passed through `!!` can print
  `nova: unhandled Fail: <typed err>`. Inspect the error before propagating
  it if you need to identify the payload.
- [Strict effect checking](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2634) can miss transitive effects in typed
  closures with an empty or omitted effect row. Check callback bodies
  explicitly.
- A call used directly as a [record spread](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2638) can fail to compile.
  Bind the result to a local before spreading it.
- Moving a resource between bindings can cause [duplicate cleanup](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2099).
  Consume it through the original owner.
- [Channel wait cancellation](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2631) can interrupt cleanup in a helper.
  No general workaround has been verified.
- A [timed scope](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2574) can leave the main thread waiting after early
  exit. A [suspended join](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2630) can remain silent. Use an external
  timeout to bound the process.
- A nested Linux workload aborted when the [garbage collector](https://github.com/nv-lang/nova/blob/a64549f8bf84067f036ee65c22d61e22c34513d4/docs/plans/221.1-bug-sweep.md#L2573)
  could not deliver a stop-the-world signal. No general workaround is known.

## Artifacts

| Target | Archive |
|---|---|
| Linux x86_64 | `nova-oracle-0.1.13-linux-x86_64.tar.gz` |
| Windows x86_64 | `nova-oracle-0.1.13-windows-x86_64.zip` |
| Source | `nova-oracle-0.1.13-src.tar.gz` |

The `oracle-release-linux` and `windows-oracle-package` workflows built
the packages from the [tagged commit](https://github.com/nv-lang/nova/commit/a64549f8bf84067f036ee65c22d61e22c34513d4 "2026-12-06 — Wire both determinism guards into the push tier and the rules page").
With all three archives and `SHA256SUMS` in one directory, run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.12...oracle-v0.1.13)
