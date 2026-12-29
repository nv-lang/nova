<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.14 (alpha)

Oracle 0.1.14 checks whether callbacks can safely run in another fiber.
It also changes how native builds store sums and compiles large programs
in parallel by default. Before upgrading from 0.1.13, check callback types,
recursive variants and `forbid` lists. This release provides a Linux x86_64
binary and a source archive.

## Upgrading

- Separate effects with spaces. Change `forbid Net, Db { ... }` to
  `forbid Net Db { ... }` and `#forbid Net, Fs` to `#forbid Net Fs`.
- Check callbacks invoked inside `spawn`, `detach`, `parallel for` and
  `#os_thread`. A parameter of type `fn() -> T` alone does not establish
  that it can cross a fiber boundary. Use `fn() forbid Exclusive -> T`
  or a [bounded effect row](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/exclusive/exclusive_forbid_row_var_pos.nv)
  such as `[E forbid Exclusive]`. Check both arguments of `race2`.
- If Oracle reports `E_FIBER_UNSAFE_ARG`, check what the closure captures.
  Create mutable state inside the child, transfer ownership when appropriate,
  or share data through a mutex, atomic cell or channel. Adding a bound to a
  parameter cannot make an unsafe capture safe. Remove obsolete
  `NOVA_EXCLUSIVE` and `NOVA_FIBER_INDIRECT` settings from build scripts.
- Rebuild native code with the matching compiler, runtime and standard
  library. For `E_RECURSIVE_NEEDS_INDIRECT`, put `indirect` on the variant
  that would contain the sum recursively. See the [linked list](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/std/src/collections/linkedlist.nv#L45).
- Supply type arguments for generic protocols in value positions. Replace
  a generic protocol literal with a concrete implementation. Generic
  protocols can still serve as [type parameter bounds](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/standalone/p31_generic_protocol_bound_pos.nv).
- If you maintain the channel implementation, replace `set_arm_at(i, v)`
  with `arm_at(i, v)` and `set_pos(v)` with `pos(v)`. These writers return
  the receiver. Ordinary `select` expressions keep their syntax.
- Install `lld` for the default Linux build. Set `NOVA_MULTI_TU=0` to
  compile a single C file as in 0.1.13.

## Changed

- **Breaking:** Commas in `forbid` blocks and `#forbid` file attributes
  now cause a compile error. The diagnostic shows the space-separated
  form required by [D63](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec/decisions/04-effects.md#L3875).
- **Breaking:** Oracle infers `Exclusive` when a closure captures a
  non-shareable value by reference and another holder exists or cannot be
  ruled out. The check applies when passing or invoking the callback at
  a fiber boundary. Synchronous calls can still use the closure.
  [`race2`](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/std/src/concurrency/cancellation.nv#L62-L70) now requires
  both competitors to exclude `Exclusive`. The check is always enabled.
  Invoking a callback without a proven bound in a detached task can
  produce [`E_FIBER_UNSAFE_CALL`](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/neg/exclusive_polaris_neg_detach_clean_unbounded.nv).
- **Breaking:** Oracle stores eligible sums by value, including concrete
  generic instances, `Option` payloads and vector elements. Recursive
  variants that would have infinite size require explicit `indirect`.
  Native size and alignment queries follow the emitted layout. See
  [D477](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec/decisions/02-types.md#L20190),
  [D488](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec/decisions/02-types.md#L20828) and
  [D507](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec/decisions/02-types.md#L21471).
  `NOVA_KILL_A4=1` restores the previous representation.
- **Breaking:** `nova check` rejects a bare generic protocol in a value
  type and [generic protocol literals](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/neg/p31_generic_protocol_value_neg.nv)
  that previously failed during native compilation.
- **Breaking:** The internal `nvchan` writers `SelectArms.set_arm_at`,
  `SelectRecv.set_pos` and `SelectSend.set_pos` were renamed as described
  in Upgrading.
- [`AtomicIntCell` and `AtomicBoolCell`](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/std/src/runtime/sync.nv#L2820)
  no longer require a mutable receiver for atomic updates. Literal memory
  orders on `AtomicInt.load` and `AtomicInt.store` no longer allocate.
- Large generated C is split into several translation units compiled in
  parallel by default ([plan 209](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/209-multi-tu-codegen.md), [plan 260](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/260-gate-speed-optimizations.md) measure 8). `nova test` splits any
  unit over ~2 MB or ~200 top-level functions; `nova build` emits one C unit
  per logical module. `NOVA_MULTI_TU=0` restores the single-`.c` build of
  0.1.13. A unit whose top-level definitions collide is built unsplit, so
  what it reports does not change. Measured on Linux, 20 cores, clang 18.1.3,
  three runs per mode: the conformance mega-CU 22.3 s -> 17.9 s; the full
  `spec_tests` + `std` corpus 113 s -> 129 s; a warm `nova build` of the
  aggregator flagship 2.26 s -> 1.10 s (the per-module emission is cached
  like the single `.c`).
- Experimental per-module builds ([plan 297](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/297-per-module-cu.md), stage two) scope private C
  declarations to the units that use them and retain separate depfiles
  for each compilation profile. On the [Canopus](https://github.com/nv-lang/canopus) stand a private function
  edit rebuilt 2 of 91 objects instead of 91. Returning to either warm
  profile reused all 91 objects.
- Buffered `std.concurrency.nvchan` sends and receives can bypass the
  channel mutex when no `select` arms are registered. On the Selectel
  test host, four producers and four consumers transferred 400,000 values
  through a 64-slot buffer in about 121–125 ms with `nvchan` and 141–173 ms
  with the built-in `Channel` (seven interleaved runs per implementation).
  See [channel measurements](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/244-channel-in-nova.md)
  and the remaining stall under Known issues.

## Fixed

- A type alias can call its target's constructors. An
  [alias's own method or constructor](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/standalone/p31_alias_own_ctor_pos.nv)
  takes precedence over a target member with the same name.
  Same-named types in different modules retain their identities in C.
- A function returned by an imported call keeps its declared signature.
  A function received through a channel or extracted from `Option`
  can be called with the correct argument and result types.
- Explicit method type arguments no longer bypass effect checks.
  Closures capturing a channel endpoint no longer acquire `Exclusive`
  solely because they hold that endpoint.
- If every arm is disabled, `select` takes its default when present.
  A parked select with only value arms now reports
  [`select: all channels closed`](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/standalone/select_close_while_parked_panic.nv)
  when no channel can supply a value. A remaining live arm can still win.
- Receiving from a buffered channel wakes a waiting send arm when space
  becomes available. A cancelled wait releases its registration for reuse.
- Cancelling the [first semaphore waiter](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/standalone/semaphore_cancel_head_wakes_tail.nv)
  wakes queued callers that can use the available permits.
  [`Condvar.wait_for`](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/standalone/condvar_wait_for_timer_error.nv)
  no longer deadlocks by taking the caller's mutex twice if timer setup fails.
- `nova test`, `nova test-build` and `nova build` create private, randomly
  named temporary directories ([2090](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2572)). Normal exits, errors,
  test timeouts and unwinding panics remove the directory. A forced kill
  can leave it behind. `--keep-artifacts` preserves it and prints its path.
- Overlapping test paths no longer run the same file twice or delete a
  parallel job's build directory.
- MSVC uses a single C unit even when splitting is requested. Split builds
  now link programs using `TimeoutError` or a `Supervisor` handler.
- Module constants and read-only bindings are no longer mistaken for
  captures in nested bodies. A protocol method can still refer to a local
  that shadows a module binding.
- A release build that printed during module initialization could crash
  after garbage collection. The runtime keeps the default effect handler
  alive across collections ([1420](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L1804)).
- After cancellation or a nonlocal exit, optimized builds use the latest
  mutable values for cleanup. A cancelled `select` no longer leaves stale
  registrations that block the next receive ([691](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L1080)). Handler
  factories with several operations compile without referring to locals
  outside the operation's scope, fixing the native build of
  [Polaris 0.2.8](https://github.com/nv-lang/nova-polaris/tree/v0.2.8).
- A worker change no longer loses a pending mutex unlock. Preemption
  during parking no longer strands a fiber whose wakeup already arrived.
  A worker exiting a fiber releases its slot before another fiber reuses it.
- A wakeup under masked cancellation no longer grants a lock or permit
  before handoff. Cancelled waiters unlink from the queue.
  A cancelled `Once.call_once` body no longer reports an uninitialized
  error message in release builds.
- Nested `Option` patterns preserve the concrete generic sum type. A
  `??` binding in a generic method now has the payload type.

## Added

- A generic function can propagate the effects of a callback. For example,
  `fn run[E effects](f fn() E -> ()) E -> ()`
  [infers the row](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/standalone/effect_row_propagation_pos_inferred.nv)
  at the call. A function type can take
  [several effects in one row](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec_tests/conformance/standalone/effect_row_type_arg_multi_pos.nv).
- Use `forbid Exclusive` on a callback type or a row bound to state a
  fiber-safety requirement under [D493](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec/decisions/04-effects.md#current-d493).
  The marker is inferred at closure creation. A synchronous caller does
  not need to add the marker to its own effect list.

## Known issues

- A concurrent [channel workload](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L5585-L5600) still stalled in 3 of
  300 runs with five parallel test processes. No general workaround has
  been verified. This is separate from the lost wakeups fixed above.
- In this version a [`supervised` result expression](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec/decisions/06-concurrency.md#L7250)
  runs after child joins. A helper can still execute statements after
  a [cancelled wait](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/spec/decisions/06-concurrency.md#L8533).
  Do not depend on the 0.1.15 ordering when targeting 0.1.14.
- [Layered channel cancellation](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2631) can interrupt an operation
  before its cleanup protocol finishes. No general workaround is known.
- A [timed scope](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2574) can leave the main thread waiting after early
  exit. A [suspended join](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2630) may emit no idle diagnostic. Use an
  external timeout to bound the process.
- A nested Linux workload aborted when the [collector](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2573) could
  not deliver a stop-the-world signal. No general workaround is known.
- Moving an owned resource into another binding can trigger
  [duplicate cleanup](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2099). Consume it through the original binding.
- [Strict effect checking](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2634) can miss transitive effects in a
  typed closure with an omitted or empty row. Audit callback bodies
  explicitly. [Typed errors](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L1081) propagated by `!!` can display
  `<typed err>`. Inspect the error before propagation if its type matters.
- Bind a function result to a local before using it as a
  [record spread](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2638). A direct call can fail to compile.
- A warm build can ignore [`--no-field-cache`](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2639). Use
  `NOVA_CACHE=0` when comparing generated output.
- The [MSVC process suite](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docs/plans/221.1-bug-sweep.md#L2611) can report a false integer overflow
  during a child wait. Use Clang for affected source builds.

## Artifacts

- Linux x86_64 — `nova-oracle-0.1.14-linux-x86_64.tar.gz`
- Source — `nova-oracle-0.1.14-src.tar.gz`

The Linux archive was built from the [release commit](https://github.com/nv-lang/nova/commit/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b "2026-12-11 — reg: row 2159 keeps one verdict; row 2189 is the silent exit of the per-module determinism guard")
with [the packaging script](https://github.com/nv-lang/nova/blob/265cb7f0a64ec6e3325edcdb2c36c3df20f0781b/docker/release/package-linux.sh).
The release image included `lld`. The Dockerfile at the tag omits it,
which caused the automated build to fail with `invalid linker name`.
Add `lld` to the image package list before rebuilding. No Windows binary was published.

With both archives and `SHA256SUMS` in the same directory, run
`sha256sum -c SHA256SUMS` to check both downloads.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.13...oracle-v0.1.14)
