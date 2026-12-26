<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.17 (alpha)

Upgrading from Oracle 0.1.16 requires changes to some programs.
Cancellation can now skip code following a wait in a helper function.
Strict effect checking can reject closures that compiled with 0.1.16.
Inline `Fail` handlers must exit explicitly. If a child failure escalates,
the owner handles it after joining the children and running cleanup.

## Upgrading

- Handle recoverable failures inside the child if recovery must run there.
  For errors that reach the owner, move recovery outside the supervised
  scope. Do not rely on the outer handler to release a resource that a
  child needs in order to finish. See the [nested failure example](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/p2336_fail_payload.nv).
- Update the compiler and standard library together and rebuild native programs.
  If you package the runtime headers yourself, include [vela_runq.h](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/compiler-codegen/nova_rt/vela_runq.h)
  alongside the existing `runq.h` include.
- Audit both the owner of a supervised scope and its children. Register
  protected cleanup **before** a cancellable wait. Move mandatory actions
  such as releasing a permit out of the statements following `send`, `recv`
  or `select`. Apply the same rule to sleep, I/O and synchronization waits
  inside helpers at every call depth. Do not retry a transfer
  that already completed. For process and PTY waits, also handle
  `Err(Interrupted)` in this version (see Known issues).
- Run `nova check` with `--strict-effects` on your project. For
  `E_UNDECLARED_TRANSITIVE_EFFECT`, declare the effect on the closure itself
  and update the callback type where necessary, or handle the effect inside
  the closure. An enclosing handler or the caller's effect row is insufficient.
- In a `Fail` handler, use `interrupt value` to supply a result to the
  enclosing `with`. Use `interrupt ()` for a unit result. A handler that
  throws or otherwise never returns needs no additional `interrupt`.
  A normal return now produces `E_FAIL_HANDLER_RETURN`. Check each branch.
  For a [working example](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/p2332_fail_paths.nv),
  see how each branch either interrupts or calls a function returning `never`.
- Update [the example dependencies](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/examples/nova.lock.toml#L15-L29)
  to [nova-http 0.3.5](https://github.com/nv-lang/nova-http/tree/v0.3.5) and
  [Polaris 0.2.12](https://github.com/nv-lang/nova-polaris/tree/v0.2.12).
  Both packages now exit timeout handlers explicitly.
  The latter also includes the four callback effect
  annotations introduced in 0.2.11. Refresh your lockfile if you use
  these packages.

## Changed

- **Breaking:** An inline `Fail` handler must interrupt the enclosing
  `with` or leave the handler without returning. Oracle rejects a normal
  return, including an implicit unit result on just one path
  ([2332](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2854)).
- **Breaking:** Under [D414](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec/decisions/06-concurrency.md#current-d414),
  a child no longer calls the owner's outer `Fail` handler directly.
  A handler installed inside the child still runs there. A supervisor's
  `Stop` decision prevents escalation. After join and cleanup, the owner
  delivers the primary user failure once, preserving its typed payload
  and suppressed failures. Panics and cancellation bypass `Fail`
  ([2336](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/p2336_fail_join.nv)).
- **Breaking:** Under [D442](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec/decisions/06-concurrency.md#current-d442),
  structural cancellation that wins an unmasked wait raises internal
  `CANCEL` with the scope's reason for owners and children alike. The backend
  first finishes its wait protocol and releases untransferred resources.
  Ordinary code after the interrupted wait is skipped. Register protected
  cleanup in advance. The rule requires each layer to run it once during
  unwinding before the handler runs. See [2331](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2853) for nested handlers.
  A mask defers delivery until the next unmasked suspension point.
  A completed channel transfer or a `FIRED` select arm keeps its result
  under [D508](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec/decisions/06-concurrency.md#current-d508).
- **Breaking:** With `--strict-effects`, [typed closures](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/compiler-codegen/tests/strict_effects_flag.rs#L143-L187)
  must account for transitive effects in their own body or effect row,
  even when the row is empty or omitted. Declare or handle each effect
  locally. This check is specific to strict mode.

## Fixed

- A [TCP write after a peer disconnect](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r1862_tcp_peer_drop.nv)
  on Windows could cause `std.io.write_all` to retry indefinitely. When
  libuv reports cancellation without a cancelled Nova wait or scope,
  TCP now returns `NetError.Closed`, which maps to
  [`ErrorKind.NotConnected`](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/std/src/net/error.nv). This also stops retries on a stream already
  closed by an earlier read timeout.

- A vector field now keeps its [record element type](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r2344_forward_record_vec.nv)
  in generated C even when the element is declared after the containing record.
- A record can store [channel endpoints](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/p2333_channel_fields.nv)
  without generating conflicting C declarations for `ChanReader` and `ChanWriter`.
  The same fix applies to sum variants containing channel endpoints.

- When an enclosing token cancels a wait inside a timed scope, Oracle
  joins the children and propagates the cancellation before the caller
  can read a missing result ([2339](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r2339_outer_cancel.nv)).
  When the scope's own deadline expires, its [local `on_timeout` handler](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r2342_on_timeout_precedence.nv)
  handles the deadline instead of an outer `Fail` handler. Without a local
  handler, Oracle raises `TimeoutError`. A nested timeout no longer cancels the caller's next sleep ([2340](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r2340_nested_timeout_release.nv)).
- A failure raised by `Supervisor.on_child_fail` goes through the scope's
  error selection before an outer handler can interrupt the join
  ([2341](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/supervisor_escalate_test.nv)).
- Borrowing a resource in an effect call keeps cleanup armed, even when
  a function with the same name consumes its argument
  ([2337](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r2337_effect_namesake.nv)).
- Cancellation restores the paired failure and interrupt frames before
  a timeout handler runs ([2334](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r2334_interrupt_after_cancel.nv)).
  The scheduler now wakes the sleeping owner of a nested scope without
  waiting for the original sleep to expire ([2335](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r2335_owner_sleep.nv)).

- When cancellation leaves a nested `with`, Oracle restores the outer
  effect handler before running enclosing cleanup ([2331](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/r2331_net_deadline.nv)).

- When a call in `spawn` or `detach` uses only default arguments, the
  generated names no longer hide a variable captured from the caller.
  An explicit argument still uses the caller's value ([2329](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec_tests/conformance/standalone/p2329_coalesce_outer.nv)).

- A move to another `consume` binding transfers cleanup only on the path
  that takes ownership ([1711](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2099)). When returning a tuple of resources,
  the callee retains cleanup until every element succeeds. The caller then
  owns the resources ([2328](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2850)).
- Vela publishes cancellation and the outcome of an I/O race together.
  A result that was ready first keeps priority ([2322](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2844)).
  If cancellation wins before a successful file open, the runtime closes
  the discarded descriptor. It cleans each filesystem request once and
  handles directory EOF and repeated close without accessing a released
  request ([2319–2321](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2841-L2843)).
- A record spread can use a function call directly. Oracle evaluates it
  once ([2154](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2638)). Object literals now wrap shorthand fields,
  reassigned locals and named constants in the expected sum variant,
  including [JSON fields](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2848-L2849).
- A guarded `Vec[str].contains` can return a Boolean without triggering
  `E_LOCK_VIEW_ESCAPE`. The [primitive comparison rule](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2852) does not
  permit arbitrary user comparisons or returning the protected vector.
- `!!` preserves the typed error payload and reports its type in text and
  the JSON `payload_type` field ([692](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L1081)). A `match` inside `interrupt`
  can bind a name in one arm and read the outer name in another ([2323](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2845)).
- Changing field-cache settings invalidates [cached build results](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2639).
  Multi-file C builds recognize directives after comments, including with
  `#no_prelude`. String literals retain bytes that resemble internal
  section markers or `TypeId` placeholders ([2324–2325](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2846-L2847)).

## Added

- Integer values now support [checked_to_unix_millis()](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/std/src/time/duration/timestamp.nv#L52-L70).
  It returns `Some(Timestamp)` for Unix milliseconds from −9,223,372,036,854
  through 9,223,372,036,854 inclusive and `None` outside that range.
  Use it for external timestamps that might overflow nanoseconds.

## Known issues

If GitHub cannot display a linked entry, search the [raw registry](https://raw.githubusercontent.com/nv-lang/nova/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md)
by number or search for `wake_guard` for the channel stall.

### Concurrency and collection

- In 0.1.17 a cancelled [`Child.wait()`](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/std/src/os/proc.nv)
  or [`PtyChild.wait()`](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/std/src/os/pty.nv) can still return
  `Err(Interrupted)` and allow the next statement to run. Check the
  result before continuing. Register cleanup before waiting. This behavior
  changes in [0.1.18](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.18).

The [late mutex contender test (2343)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2865)
intermittently missed its 1.5-second deadline in Linux CI. The timer also
covers setup. The test now waits for the contender to signal readiness
before opening the observation window. The deadline is unchanged.
The original failure does not establish a lost wakeup.

The following historical failures have no verified general workaround.

- [Concurrent nvchan progress](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L5531-L5539). A four-producer,
  four-consumer workload stalled with `wake_guard`. The stall did not recur
  in the recorded runs after its removal. The cause remains unknown.
- [Detached shutdown (2191)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2704). A program can stall or exit with code 70
  after its tests finish. The nested join fix does not explain the original exit.
- [Scheduler crashes (2200)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2712). Historical crashes involving sleep frames
  remain unexplained despite successful stress runs.
- [Main-thread timers (2092)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2574). Early exit or cancellation of a timed
  scope has left the main thread waiting until the test deadline.
- [Collector signals (2091)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2573). A nested Linux workload aborted when
  Boehm GC could not deliver a stop-the-world signal.

Separately, [incremental collection (2257)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2770) has been associated with
a Linux crash. Leave it disabled at the Linux default. Short runs in both
modes did not establish the cause.

### Checking and diagnostics

- A record with a `[]JsonValue` field cannot derive `Serialize` because
  [`JsonValue` lacks that implementation](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/std/src/encoding/serde/json.nv#L392-L395).
  Write the JSON array directly if you need to preserve its exact bytes.

- [Numeric loop bindings (2318)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2840). Oracle can accept a narrowing
  loop variable for an existing integer array. Keep the element type and
  check the range before converting explicitly.
- [Cleanup scope (672)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L1061). [D432](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/spec/decisions/02-types.md#current-d432)
  covers eligible non-container consume parameters, typed closure parameters
  and consume-scope results in block bodies with effect-free `@cleanup`.
  A consume receiver still needs explicit consumption. Consume each
  `while` pattern binding on
  every path through the iteration. Untyped closure parameters fall outside
  this rule.
- [Idle diagnostics (2155)](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/221.1-bug-sweep.md#L2630). The join check runs when a coroutine
  resumes. A permanently suspended join can remain silent. Use an external
  timeout to bound the wait.

## Artifacts

Download `nova-oracle-0.1.17-linux-x86_64.tar.gz` for Linux or
`nova-oracle-0.1.17-windows-x86_64.zip` for Windows. The Windows ZIP
also includes the language server. The source archive
`nova-oracle-0.1.17-src.tar.gz` includes the pinned submodules.

Compare the SHA-256 digest of each download with its entry in `SHA256SUMS`.
With all three archives and the checksum file in one directory, run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.16...oracle-v0.1.17)
