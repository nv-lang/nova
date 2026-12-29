<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.11 (alpha)

Oracle 0.1.11 (alpha) lets network layers finish cleanup before cancellation
reaches the caller. It also fixes a process launch deadlock, rejects malformed
UTF-8 in buffered reads and speeds up rebuilds that check many type declarations.

## Changed

- The compiler indexes type declarations for `consume` checks. It keeps
  the first declaration in module order and rebuilds the index after edits.
  [Compiler comparisons](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/CHANGELOG.md#L35-L42) found matching diagnostics
  across 2,922 sources and byte-identical C output for 822 file pairs.
  On [Canopus](https://github.com/nv-lang/canopus) revision `c4aeb8a6` with
  [`nova-compress`](https://github.com/nv-lang/nova-compress) 0.2.2 on Selectel, median rebuild time over three runs
  per mode fell from 366.05 to 144.56 seconds in dev and from 434.00 to
  145.24 seconds in release. Host load varied.

  In a separate release-mode Clang comparison on [Canopus revision `7f23df4f`](https://github.com/nv-lang/canopus/commit/7f23df4f84065772533c9cfd97aab7205d9361ea "2026-12-02 — 369 Fix daemon smoke transport and update settings fixtures"),
  the median of three rebuilds after identical edits fell from 420.730 seconds
  with Oracle 0.1.10 to 129.174 seconds with the [0.1.11 candidate](https://github.com/nv-lang/nova/commit/3bd3c07b3ebe54354640962d4cd0c74aba0652dd "2026-12-02 — Move the UTF-8 range test to a test peer").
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

## Fixed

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

## Added

- Set [`NOVA_WATCHDOG_DUMP_IDLE_SECS`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2630) to a positive integer to
  dump runtime state once when the number of live children in a supervised
  join stays unchanged for that many seconds. Children waiting on I/O count
  as live. The dump includes fiber return addresses on Linux x86-64.
  The option is off by default. Use an external timeout to stop a stalled run.

## Known issues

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

## Artifacts

- Linux x86-64 — `nova-oracle-0.1.11-linux-x86_64.tar.gz`
- Windows x86-64 — `nova-oracle-0.1.11-windows-x86_64.zip`
- Source — `nova-oracle-0.1.11-src.tar.gz`
- SHA-256 manifest — `SHA256SUMS`

Download the manifest alongside the packages and check them with
`sha256sum -c SHA256SUMS`.

Source commit `e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e`. [Linux and source build](https://github.com/nv-lang/nova/actions/runs/46985323294) · [Windows build](https://github.com/nv-lang/nova/actions/runs/46985331925). Both package workflows verify clean extraction.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.10...oracle-v0.1.11)
