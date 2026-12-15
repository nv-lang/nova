<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.16 (alpha)

Oracle 0.1.16 checks ownership when you pass mutable data to a fiber, so
programs that reuse transferred arrays may need source changes. This alpha
also fixes nested JSON literals, channel closure, short sleeps and failed TCP
connections.

## Upgrading

- Update the compiler and standard library together. Rebuild native programs
  to pick up the runtime changes.
- **[Canopus](https://github.com/nv-lang/canopus) migration.** If Oracle cannot verify that a helper returns an isolated array,
  build a separate local array for the child before launch. Populate it with independent
  elements, then pass that local to `spawn consume` or `detach consume`.
  The parent can keep the original. Assigning the original to another name
  leaves both names pointing to the same array. A shallow copy also leaves
  any mutable elements shared. See the [local array transfer examples](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/spec_tests/conformance/standalone/p299_transfer.nv).
- For an ordinary `consume` block, use a resource with an applicable
  `Cleanup[E]` implementation. Use a regular local binding for plain data.
- If a typed expression no longer converts to a sum, call the variant
  constructor explicitly. If you own the sum and want implicit conversion,
  mark its declaration with `#coerce` and check for ambiguous payload types.

## Changed

- **Breaking:** [D503](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/spec/decisions/06-concurrency.md#current-d503)
  checks the whole transfer list at launch. For ordinary mutable data,
  Oracle must prove local isolation of all reachable mutable state. An
  unknown escape, a second capture or a repeated mutable group prevents
  transfer. The child gets the original object. The parent loses access
  through every alias, even after the join. Move a separate array if needed.
  For independent values, `=` takes a snapshot and leaves the source usable.
  Without `=`, the named binding moves. Tracked resources always move.
- **Breaking:** [D196](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/spec/decisions/03-syntax.md#current-d196)
  requires applicable cleanup for both named and computed initializers of
  ordinary `consume` blocks, including inside fibers. Replace plain-data
  blocks with local bindings. Fiber snapshots follow the fiber transfer rules above.
- **Breaking:** [D496](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/spec/decisions/02-types.md#current-d496)
  requires the target sum to opt in for implicit wrapping of typed values,
  including those inside literals. Use an explicit constructor for unmarked
  sums. Literal inference still works with a known target type.

## Fixed

- At fiber launch, Oracle disarms the parent's automatic cleanup for a
  transferred resource. The child owns cleanup. Ordinary rebinding remains
  a separate [open issue (1711)](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2099).
- `JsonObject` literals now wrap typed string fields such as `kind: item.kind`
  in generated C. Nested objects and arrays, including empty containers,
  retain their JSON structure through serialization and parsing ([2306–2308](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2825-L2829)).
- Oracle resolves generic methods and consumed fields using the declaring
  module. Imported aliases and qualified annotations retain concrete C types.
  A local `ChanRx` no longer hides the imported standard endpoint in
  `select` ([2094](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2576), [2234–2236](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2747-L2749), [2311](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2833)).
- On Windows, MSVC overflow checks use the result width and signedness,
  including for `u64`, and preserve wrapped results. Long top-level string
  constants use byte arrays so the Unicode tables compile without C2026
  ([2304, 2305](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2821-L2823)).
- When an `nvchan` channel closes, receivers recheck the buffer after
  admitted sends finish. They drain accepted values before returning
  `None` ([2309](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2831)).
- Vela checks elapsed monotonic time on both sleep paths and rearms early
  timers. An uncancelled `Duration.sleep()` now waits at least the requested
  interval. Cancellation can still interrupt it ([D316](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/spec/decisions/04-effects.md#L7040), [2315](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2837)).
- After an asynchronous TCP connection failure, Vela preserves the original
  error and [requests closure on the owning event loop](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/compiler-codegen/nova_rt/net.c#L1035-L1053).
  If cancellation and failure overlap, only one of them closes the socket.
  In a [Linux reconnect test](https://github.com/nv-lang/nova/blob/d84ecffc3e5f6346197b5ffa200be21bfe2d445c/docs/plans/221.1-bug-sweep.md#L2838),
  the daemon recovered twice and held steady at
  119 file descriptors, including two sockets. The test used the array
  migration described above.

## Added

- `JsonValue` and `SqlValue` now use `#coerce` on their sum declarations.
  Oracle can wrap a typed value when exactly one variant takes a single
  argument of that exact type. This conversion does not widen numbers.

## Known issues

If GitHub cannot preview the large file, search the [raw issue registry](https://raw.githubusercontent.com/nv-lang/nova/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md) by number.

### Shutdown and concurrency

- **Scheduler crashes ([2200](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2712)):** historical crashes during sleep remain
  unexplained. The earlier stress runs did not establish the cause.
  No general workaround is known.

- **Detached shutdown ([2191](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2704)):** a concurrent program can finish its tests but
  stall while draining remaining fibers or exit with code 70. There is no
  validated general workaround. The [cross-worker join test](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/spec_tests/conformance/standalone/p2191_detached_cross_join.nv) covers one shutdown sequence. The original reported failure remains unexplained.
- **[Concurrent nvchan progress](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L7812):** a residual investigation records a process
  stopping under concurrent send, receive and select workloads. Its cause
  remains unresolved; no validated general workaround is known. The typed
  select rewrite and passing acceptance tests do not establish that the
  historical incident is closed.
- **Layered channel cancellation ([2159](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2631)):** cancellation of a channel wait
  inside a resource layer can stop the wait before that layer finishes its
  cleanup protocol. There is no validated general workaround.
- **Main-thread timer investigation ([2092](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2574)):** an early return from a timed or
  cancelled scope has historically left the main thread waiting until the
  test deadline. The mechanism remains unresolved; no validated workaround
  is known. The late-deadline registration fix does not establish a cause for
  that historical incident.
- **Collector signal delivery ([2091](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2573)):** a Linux nested-scope test has
  historically aborted when Boehm GC could not deliver its stop-the-world
  signal. The cause remains unresolved; no validated workaround is known.

### Checking and diagnostics

- **Strict effects ([2149](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2634)):** a typed closure with an omitted or empty effect
  row can evade transitive checking under `--strict-effects`. No validated
  workaround makes that form fully checked.
- **Typed error display ([692](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L1081)):** `!!` on a typed error can print `<typed err>`
  instead of retaining the payload type. There is no validated workaround
  for preserving the payload through this form.
- **Negative test matching ([2153](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2637)):** a negative fixture can pass without all
  expected diagnostic cells being checked. Inspect `nova check` diagnostics
  and each expected line directly when validating such a fixture.

### Source and build workarounds

- **MSVC process waits ([2129](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2611)):** earlier Windows builds reported
  `integer overflow: +` while waiting for a child or applying a timeout.
  The [MSVC process suite](https://github.com/nv-lang/nova/actions/runs/49464054867/job/152267989400)
  passed on the 0.1.16 candidate. The original cause remains unconfirmed.
- **Record spread ([2154](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2638)):** a call used directly as the source of a record
  spread can be rejected. Bind its result to a named local before spreading
  it.
- **Diagnostic field-cache switch ([2156](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2639)):** a warm
  `nova build --no-field-cache` can reuse cached generated C. Set
  `NOVA_CACHE=0` when using this diagnostic switch.
- **Cleanup scope ([672](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L1061)):** [D432](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/spec/decisions/02-types.md#current-d432) rev-2 automatic cleanup covers eligible
  non-container block-body forms with effect-free `@cleanup`. Do not infer
  that this rule covers consume receivers or every pattern-binding form.
  The remaining ownership obligations are still under review.
- **[Idle diagnostics](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2630):** the coroutine-owned join diagnostic checks an active
  join when it runs. It does not provide a per-join tick for a coroutine that
  never resumes, or make arbitrary blocking native calls drive libuv timers.

- **Resource rebinding ([1711](https://github.com/nv-lang/nova/blob/56d5ff8c7b6286e5cd7e16ac834cac90615b2482/docs/plans/221.1-bug-sweep.md#L2099)):** moving an outer `consume` binding into
  another ordinary binding can still run cleanup twice. Avoid rebinding
  the resource and consume it through its original owner.

## Artifacts

Download `nova-oracle-0.1.16-linux-x86_64.tar.gz` for Linux or
`nova-oracle-0.1.16-windows-x86_64.zip` for Windows.
Both executable archives use [the same compiler, standard library and runtime sources](https://github.com/nv-lang/nova/commit/56d5ff8c7b6286e5cd7e16ac834cac90615b2482) (2026-12-15, "Close failed TCP connects on the owning loop and retain the original error").
The Linux build uses Rust 1.85.0 in Docker and the Selectel mirror for Ubuntu
build dependencies. The Windows build uses the Windows packaging workflow
with the pinned Boehm GC and includes the language server.

The source archive `nova-oracle-0.1.16-src.tar.gz` includes the pinned
submodules. Compare the SHA-256 digest of each download with its entry
in `SHA256SUMS`. With all three archives in one directory, run
`sha256sum -c SHA256SUMS` there.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.15...oracle-v0.1.16)
