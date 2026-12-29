<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.12 (alpha)

Oracle 0.1.12 adds `select` for channels in `std.concurrency.nvchan` and
fixes crashes when timed scopes finish on a different worker. Before
upgrading from 0.1.11, migrate bulk memory operations to pointer methods
and review negative tests that check diagnostic locations.

## Upgrading

- Rename `p.dist(q)` to `p.offset_from(q)`. The result is still the signed
  difference `p - q` in elements. User-defined `@dist` methods on other
  types are unaffected.
- Keep bulk operations inside `unsafe`. When copying from a source to a
  destination, the destination becomes the receiver of `copy_from`.

  | Previous call | Replacement |
  |---|---|
  | `RawMem.copy(src, dst, n)` | `dst.copy_from(src, n)` |
  | `RawMem.copy_n(src, dst, n)` | `dst.copy_from(src, n)` |
  | `RawMem.copy_nonoverlapping(src, dst, n)` | `dst.copy_from_nonoverlapping(src, n)` |
  | `RawMem.copy_n_nonoverlapping(src, dst, n)` | `dst.copy_from_nonoverlapping(src, n)` |
  | `RawMem.zero_n(dst, n)` | `dst.zero_elements(n)` |
  | `RawMem.fill(dst, v, n)` | `dst.fill_bytes(v, n)` |
  | `RawMem.compare(a, b, n)` | `a.compare_bytes(b, n)` |

  Copy and zero counts are in elements. For `u8`, each element is one
  byte. Use the nonoverlapping forms only for disjoint ranges. Ordinary
  copies support overlap. See the [pointer examples](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec_tests/conformance/d216_ptr_bulk_ops_174_5.nv).
- Replace built-in scalar `T.try_parse(text)` with the corresponding
  string method, for example `text.to_int()`. User-defined methods named
  `try_parse` still work.
- In the entry file of a negative fixture, put each
  `// nova:expect E_CODE -- reason` comment immediately **above** the line
  that produces the error. Include one such comment per expected error.
  A file-level `EXPECT_COMPILE_ERROR` without these pins retains the
  previous matching behavior.

## Removed

- **Breaking:** The [`RawMem` bulk functions](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/std/src/runtime/raw_mem.nv)
  have moved to pointers. `RawMem` retains its allocation and release APIs.
- **Breaking:** The old pointer method `dist` now produces
  [`E_POINTER_DIST_RENAMED`](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec_tests/conformance/neg/d216_ptr_dist_renamed_neg.nv).
  Use `offset_from` instead.
- **Breaking:** Oracle rejects retired scalar parsers with
  [`E_TRY_PARSE_RETRACTED`](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec_tests/conformance/neg/p1007_try_parse_retracted.nv)
  before generating C.

## Changed

- **Breaking:** For [line-pinned compile errors](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/compiler-codegen/src/test_runner.rs#L2602-L2640),
  each pin must match a separate diagnostic at the expected location.
  Missing, misplaced and additional errors fail the test.
- ASCII case conversion, string concatenation and lossy UTF-8 decoding write
  their result directly into a single owned byte buffer; ASCII case
  conversion still reuses the input when no byte needs changing.
- Unicode normalization avoids temporary scalar arrays for already composed
  starter sequences; Unicode casing creates its output builder only when a
  character changes ([row 2170](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2651)).
- `StringBuilder` appends strings, characters and repeated text without
  temporary byte views. Prefix and suffix checks compare existing bytes
  directly. These operations need no allocation when capacity is
  sufficient ([row 2170](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2651)).
- The descriptor of a read-only string byte view (`s.bytes()`) is kept in a
  stack slot of the caller when the view does not escape: as a direct call
  argument, a read-only binding read in place, in `main`, and as a function
  result read where it does not escape. Stored views are allocated as before
  ([D488](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec/decisions/02-types.md#L20821); [row 2178](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2659)).
- A [mutex guard](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec_tests/conformance/standalone/mutex_guard_stack_slot.nv) that stays
  in its function can use stack storage. Early returns still release the
  lock. Returning the guard to the caller can still require allocation.

## Fixed

- The early-deadline timer of `supervised(timeout: ...)` /
  `supervised(deadline: ...)` no longer touches its libuv handle from a
  foreign worker thread. Fibers migrate between workers, and the teardown
  issued `uv_timer_stop`/`uv_close` wherever the fiber exited, corrupting
  the owning loop's timer heap — the crash class behind the [Canopus](https://github.com/nv-lang/canopus) hub
  SIGSEGVs (defect [376](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L4145)), which then surfaced in unrelated loop operations.
  The teardown is routed to the owning loop, exactly one `uv_close` is
  issued, and the handle lives in an uncollectable block until its close
  callback. The hub scenario on revision `14061a6` passed five
  of five runs under gdb after the fix. It crashed in four of five runs
  before the fix.
- Channel timers decide fire-versus-cancel with an atomic claim: the
  `nvchan_after` fire/cancel race could issue `uv_close` twice, cancelling
  an already-fired timer read freed memory, and the `Time.after` family
  carried the same non-atomic claim.
- The `TimerMetrics` counters are atomic under M:N and no longer lose
  increments.
- The deadline of `supervised(timeout: ...)` / `supervised(deadline: ...)`
  is no longer lost when it fires while the owner runs between two waits of
  the same block ([row 2184](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2665)).
- A `return` from the body of `supervised(cancel: ...)` with an
  already-cancelled token no longer crashes: the block's exit waits for the
  driver's cancel job before the frame goes away.
- A panic thrown as a typed value keeps its payload when it crosses a fiber,
  suppressed diagnostics survive the transfer, and a `Supervisor` can
  inspect the selected failure inside its
  `on_child_fail` callback ([No.708](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L1097)).
- Raw pointer results from methods on specialized vectors use the concrete
  element type in generated C ([row 2173](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2654)).
- Field and pair literals work with transparent map aliases such as
  `JsonObject`; field shorthand uses the variable names as string keys.
- Oracle reports incompatible record, tuple and container results at
  the [return expression](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec_tests/conformance/neg/p2152_return_record_type_neg.nv).
  Check both explicit returns and final expressions against the declared
  result. A tuple or unit variant cannot stand in for a record.
- Incorrect argument counts, missing methods, wrong generic method
  arguments and effect violations no longer produce duplicate diagnostics
  for the same call.
- The checker preserves mutability restrictions through chained calls
  and substitutes the concrete element type on inferred pointer results.
  An inferred byte pointer can use `fill_bytes` or `compare_bytes` when
  its type and mutability permit the operation. Wider pointers are rejected.
- [`compare_bytes`](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec_tests/conformance/standalone/ptr_compare_bytes_detach.nv) reads both
  ranges. A detached task that calls a helper using this comparison no
  longer receives a false mutation diagnostic.
- A [zero-argument function](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec_tests/conformance/standalone/d488_sret_no_argument.nv)
  returning a record now generates valid C when the caller provides result
  storage, including calls passed as named arguments.
- Channels carrying `Option` values compile even when another type stores
  the [nested option](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec_tests/conformance/standalone/chan_option_nested_payload.nv) by value.

## Added

- Use `select` with `Chan`, `ChanTx` and `ChanRx` from
  `std.concurrency.nvchan`. Send and receive arms support immediate
  transfers, blocking and cancellation. The runtime pools waiters per
  fiber and uses one atomic decision to choose the winner. Keep one
  channel family per statement. Mixing built-in and Nova channels produces
  `E_SELECT_CHANNEL_FAMILIES`. Using `select` as a value produces
  `E_SELECT_VALUE`. With every guard false and no default, the statement
  panics with `select: no enabled arm`.
- [`ChanRx.close_after(d)`](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/std/src/concurrency/nvchan.nv#L930-L950)
  returns a one-shot `ChanRx[int]`. A positive duration produces one
  value, `1`, then closes the channel. Zero returns a closed channel.
  A negative duration aborts the process. A losing timer arm stops the
  timer and closes the channel. Create a fresh timer for another select.
- Under [D93](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec/decisions/06-concurrency.md#L2635),
  `fiber_wake_token()` identifies the current fiber while it is alive.
  Call `fiber_wake(token)` to wake it. [`fiber_park_until`](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/std/src/runtime/sync.nv#L2691-L2724)
  takes a predicate and an `Option[Duration]` timeout. It returns
  `ParkWoken` or `ParkTimedOut`. Pass `None` to wait without a deadline.
  Scope cancellation interrupts the wait.
- [`AtomicIntCell` and `AtomicBoolCell`](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/std/src/runtime/sync.nv#L2725-L2817)
  allow copies of a record to share one atomic value. Both support
  `load`, `store` and `swap`. The integer cell also supports `fetch_add`,
  `fetch_sub`, `exchange_if` and `compare_exchange`.
- [Pointer methods](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/spec/decisions/02-types.md#L10166) include
  `copy_from`, `copy_to`, their `_nonoverlapping` forms, `zero_elements`
  and `offset_from`. Writes require a writable destination.
  `fill_bytes` and `compare_bytes` count bytes and require byte pointers.
  `compare_bytes` compares unsigned bytes lexicographically and returns
  −1, 0 or 1. Missing `unsafe` produces `E_UNSAFE_REQUIRED`. A write through
  a read-only pointer produces `E_POINTER_RO_ASSIGN`. Using byte methods
  on a wider element type produces `E_PTR_BULK_BYTE_METHOD`.

## Known issues

- [Ready selects](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/244-channel-in-nova.md#L290-L304)
  took about 17.6 ms for 100,000 two-arm operations on `nvchan` versus
  3.3 ms on the built-in `Channel`. For 20,000 parked operations, the
  corresponding medians were 137 ms and 117 ms. The release-mode Clang
  benchmark used nine paired runs on a loaded Selectel i5-14500 host.
  Prefer the built-in channel if ready selects dominate.
- [`AtomicPtrCell[T]`](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/std/src/runtime/sync.nv#L2818-L2824) was
  listed in the original announcement but did not ship in this version.
  It is available in [Oracle 0.1.13](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.13).
- [An unhandled typed failure](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L1081) can print
  `nova: unhandled Fail: <typed err>`. Inspect the payload before
  propagation if you need its type.
- [Strict effect checking](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2634) can miss transitive effects in
  typed closures with an empty or omitted row. Review their bodies directly.
- A direct call used as a [record spread](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2638) can fail to compile.
  Bind the result to a local first.
- A warm build can ignore [`--no-field-cache`](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2639). Use
  `NOVA_CACHE=0` when testing this switch.
- Moving an owned resource between bindings can cause
  [duplicate cleanup](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2099). Consume it through the original binding.
- A [cancelled channel wait](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2631) can interrupt cleanup inside a
  helper. No general workaround has been verified.
- Early exit from a [timed scope](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2574) can leave the main thread
  waiting. A [suspended join](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2630) can remain silent. Use an external
  timeout to bound the process.
- A nested Linux workload aborted when the [collector](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2573) could
  not deliver a stop-the-world signal. No general workaround is known.
- [MSVC process waits](https://github.com/nv-lang/nova/blob/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef/docs/plans/221.1-bug-sweep.md#L2611) can report a false integer overflow.
  Use Clang for affected builds.

## Artifacts

| Target | Archive |
|---|---|
| Linux x86_64 | `nova-oracle-0.1.12-linux-x86_64.tar.gz` |
| Windows x86_64 | `nova-oracle-0.1.12-windows-x86_64.zip` |
| Source | `nova-oracle-0.1.12-src.tar.gz` |

The Linux and Windows packaging workflows built the archives from the
[tagged commit](https://github.com/nv-lang/nova/commit/caf3287c03c269ecfc994fa9b2cb0dbba487b1ef "2026-12-06 — Store the AtomicPtrCell repro as .nv.txt (rule 695)").
With all three archives and `SHA256SUMS` in the same directory, run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.11...oracle-v0.1.12)
