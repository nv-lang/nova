<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.15 (alpha)

Oracle 0.1.15 checks access to shared state protected by a `ro Mutex`.
The last expression of every `supervised` body now runs before the children
join. Review code that reads a child's result or relies on stopping workers
before `main` returns. This alpha also adds shortest decimal components for
`f64` and fixes lost wakeups in synchronization primitives.

## Upgrading

- Declare a stable lock field as `ro Mutex`. Add `#guarded_by(lock_field)` to a
  protected field when the lock cannot be inferred uniquely on the same
  receiver. Keep references to protected state inside the guard, return an
  independent copy, or use a checked `#borrow`, `#transfer`, or `#isolated`
  contract where the ownership proof permits it. Abstract calls need a
  verified interface contract. After a condition variable releases and
  reacquires a mutex, read the field again. A [view saved before the wait](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/neg/d446_lock_view_after_wait.nv)
  can trigger `E_LOCK_VIEW_ESCAPE`, even if a helper performs the wait.
- Audit `supervised` bodies that rely on the final expression running after
  child joins or on statements after a cancelled wait. The body now completes
  before joins under [D414](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/06-concurrency.md#current-d414) §4, and cancellation stops the continuation of
  that wait under [D442](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/06-concurrency.md#current-d442).
  To read a child's completed work, put the launch in an inner
  `supervised` scope and read the result after that scope returns.
  If a deadline expires during join, the scope discards its computed
  value. A completed send still took effect. Do not retry it solely
  because the scope timed out.
- Remove calls that rely on `runtime.shutdown()` stopping workers before
  `main` returns. It now reports a no-op; process exit stops the pool.
- If code calls the exported `std.concurrency.nvchan` select support methods
  directly, migrate from `SelectRecv`/`SelectSend` probe and leave methods to
  the [typed endpoint methods](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/std/src/concurrency/nvchan.nv).
  On `ChanRx`, use `fire_value`, `fire_closed` or `fire_any` and the matching
  `probe_value`, `probe_closed` or `probe_any`. On `ChanTx`, use `fire_send`
  and `probe_send`. Register enabled arms with `SelectArms.enable(arm)`.
  Unlink each registration with `leave_select` before recycling the frame.
  Stop reading a result from `SelectArms.recycle()`. It now returns `()`.
  Ordinary `select` expressions need no syntax change. Each arm uses a channel
  endpoint from the same family. The checker resolves the endpoint declaration
  before the C backend chooses how to wait ([D94](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/06-concurrency.md#current-d94)).
- Change a function returning `s.bytes()` as mutable `[]u8` to return
  `ro []u8`, or return `s.bytes().clone()` when an independent mutable buffer
  is required. Oracle reports `E_READONLY_COERCE` for the old return type.

## Changed

- **Breaking:** The compiler checks lock identity, guard lifetime and
  ownership across functions, generic calls, protocol slots and modules for
  `ro Mutex` protected state ([D446](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/06-concurrency.md#current-d446)). A copied wrapper that still aliases
  mutable state cannot make a protected view safe by replacing one field.
- **Breaking:** A `supervised` body's final expression runs before its children
  join ([D414](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/06-concurrency.md#current-d414) §4, amendment of 2026-12-11). An interrupted wait does not
  continue the body ([D442](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/06-concurrency.md#current-d442)).
- **Breaking:** A readonly view from `str.bytes()` cannot be returned as a
  mutable `[]u8` ([D246](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/02-types.md#current-d246)).
- **Breaking:** `runtime.shutdown()` no longer stops and restarts the worker
  pool while the program runs. It returns immediately and writes a message
  to standard error. Shutdown occurs when `main` exits.
- **Breaking:** For direct users of the select support API, the old
  `SelectRecv`/`SelectSend` probe and leave methods and the `select_value`,
  `select_closed`, `select_any` and `select_send` entry points are replaced
  by typed select-frame methods on `ChanRx` and `ChanTx`.
- At exit, detached fibers get [one second by default](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/compiler-codegen/nova_rt/runtime.c#L3800-L3812)
  to finish before cancellation. Set `NOVA_EXIT_GRACE_MS` to change the
  interval. Zero requests immediate cancellation. The runtime reports
  unfinished work on standard error and preserves the exit code from
  `main`. Wait explicitly for work that must complete.
- Linux now leaves incremental garbage collection disabled by default.
  Leave `NOVA_GC_INCREMENTAL` unset to use this default.

## Fixed

- A single guarded `select` arm checks its guard before transferring a
  value. A false guard [leaves the message queued](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/select_lone_arm_guard_false_open.nv)
  on receive and [sends nothing](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/select_lone_send_guard_false_open.nv)
  on send.
- A [mutex handoff](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/mutex_handoff_not_barged.nv)
  can no longer give two waiters ownership at once.
  [`Semaphore.try_acquire()`](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/semaphore_try_acquire_no_false_refusal.nv)
  rechecks availability when the permit count changes during acquisition.
- A [condition variable wait](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/condvar_notified_before_cancel.nv)
  completes when the waiter reacquires the mutex. Cancellation can still
  win after notification but before the waiter holds the mutex again.
- Cancellation during [`Barrier.wait_with_action()`](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/barrier_action_cancel_kind.nv)
  stays cancellation. It no longer surfaces as an unhandled `Fail`.
- A detached body now evaluates its final expression. A mutable local
  captured from a [nested block or loop](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec_tests/conformance/standalone/detach_capture_one_cell.nv)
  shares one storage location with its parent. Cancellation of a detached
  task no longer produces a spurious orphan error.
- Importing a standard library module no longer pulls its tests into a
  consumer's test run. Production builds omit test-only helpers.

- Windows compiler launches preserve Unicode temporary and toolchain paths
  even when started without a console.
- Value-sum equality uses a resolved user `@equal` or `@compare` method where
  present, including for `!=`, instead of always using structural equality.
- A cancelled `OnceCell` or `Lazy` initializer no longer leaves other waiters
  waiting on a cell that cannot finish. Cancellation poisons the cell. Completed I/O and process results
  retain READY priority over later cancellation.
- Eligible consume parameters, typed closure parameters and consume-scope
  results with a non-container type and effect-free `@cleanup` now receive
  automatic cleanup on unconsumed block-body exits ([D432](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/02-types.md#current-d432) rev-2). Effectful
  cleanup and types without `@cleanup` remain linear; consume receivers are
  outside this rule. A child join retains the kind of a scoped typed `Fail`.
- Imported function type aliases preserve their declaration identity in
  type checking. Qualified generic `Option.None` emits the contextual
  payload type, and inline protocol arguments to value-receiver methods
  receive the correct boxing for native C compilation.
- A failed process spawn closes its native handle. Parked select results and
  worker state remain rooted across garbage collection.
- `std.concurrency.nvchan` select transfers linked waiter ownership under
  the channel lock and publishes through a typed result frame. Registration
  cleanup covers cancellation, timer and channel close boundaries.
- The native build cache key includes runtime C and nested headers, so a
  runtime update does not reuse an entry built for a different revision.
- Windows builds no longer reference POSIX `nanosleep` through dormant
  synchronization diagnostic doors.
- The join idle diagnostic keeps its wait state with the coroutine across
  nested resumes and migration. A join that never resumes still has no
  per-join diagnostic tick.
- A deadline that fires between two waits of one `supervised` body now reaches
  the later wait, including through nested timed scopes. A ready result that
  wins before cancellation retains its existing priority ([D408](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/06-concurrency.md#current-d408), V6).

## Added

- [`std.runtime.fmt_buf.f64_shortest_decimal`](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/std/src/runtime/fmt_buf/shortest.nv#L435-L451)
  returns the sign, significand and base-10 exponent of the shortest
  decimal that converts back to the same `f64`. For example, `1200.0`
  gives significand `12` and exponent `2`. The result preserves negative
  zero and is `None` for NaN and infinities.

- A native test marked `EXPECT_DETACHED_FINISH` fails if the runner receives
  a shutdown grace report for unfinished detached tasks, even when the
  test process returns exit code zero.
- `nova bench run --maxprocs N` chooses the measured process's worker count;
  the default is one worker.

## Known issues

### Shutdown and concurrency

- [Scheduler crashes (2200)](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2712) have occurred in workloads involving
  sleeping fibers. The original cause remains unknown. No general
  workaround has been verified.
- [Incremental collection (2257)](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2770) was enabled during a Linux
  crash. The cause remains unconfirmed. Keep the Linux default setting.

- **Detached shutdown ([2191](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2704)):** a concurrent program can finish its tests but
  stall while draining remaining fibers or exit with code 70. There is no
  validated general workaround. The focused strict Linux child-completion
  check passes; the original reported failure remains unexplained.
- **[Concurrent nvchan progress](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L5484-L5492):** a residual investigation records a process
  stopping under concurrent send, receive and select workloads. Its cause
  remains unresolved; no validated general workaround is known. The typed
  select rewrite and passing acceptance tests do not establish that the
  historical incident is closed.
- **Layered channel cancellation ([2159](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2631)):** cancellation of a channel wait
  inside a resource layer can stop the wait before that layer finishes its
  cleanup protocol. There is no validated general workaround.
- **Main-thread timer investigation ([2092](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2574)):** an early return from a timed or
  cancelled scope has historically left the main thread waiting until the
  test deadline. The mechanism remains unresolved; no validated workaround
  is known. The late-deadline registration fix does not establish a cause for
  that historical incident.
- **Collector signal delivery ([2091](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2573)):** a Linux nested-scope test has
  historically aborted when Boehm GC could not deliver its stop-the-world
  signal. The cause remains unresolved; no validated workaround is known.

### Checking and diagnostics

- **Strict effects ([2149](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2634)):** a typed closure with an omitted or empty effect
  row can evade transitive checking under `--strict-effects`. No validated
  workaround makes that form fully checked.
- **Typed error display ([692](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L1081)):** `!!` on a typed error can print `<typed err>`
  instead of retaining the payload type. There is no validated workaround
  for preserving the payload through this form.

### Source and build workarounds

- [Resource rebinding (1711)](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2099) can cause cleanup to run twice
  after a move to another ordinary binding. Consume the resource through
  its original owner.

- **MSVC process waits ([2129](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2611)):** the optional Windows/MSVC process suite
  can fail with `integer overflow: +` while waiting for a child or applying
  its timeout. This was fixed in [0.1.16](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.16). Use the default clang toolchain;
  the same process suite passes with clang. This does not claim general
  MSVC process support.
- **Record spread ([2154](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2638)):** a call used directly as the source of a record
  spread can be rejected. Bind its result to a named local before spreading
  it.
- **Diagnostic field-cache switch ([2156](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2639)):** a warm
  `nova build --no-field-cache` can reuse cached generated C. Set
  `NOVA_CACHE=0` when using this diagnostic switch.
- **Cleanup scope ([672](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L1061)):** [D432](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/spec/decisions/02-types.md#current-d432) rev-2 automatic cleanup covers eligible
  non-container block-body forms with effect-free `@cleanup`. Do not infer
  that this rule covers consume receivers or every pattern-binding form.
  The remaining ownership obligations are still under review.
- **[Idle diagnostics (2155)](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2630):** the coroutine-owned join diagnostic checks an active
  join when it runs. It does not provide a per-join tick for a coroutine that
  never resumes. Use an external timeout to bound a stalled join.

- **Channel endpoint type spelling ([2234–2236](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/plans/221.1-bug-sweep.md#L2747-L2749)):** a generic import alias
  used as a function parameter, or a qualified endpoint annotation, can
  pass checking and then fail C compilation. A local alias over `ChanRx[T]`
  has passed a native receive test. Keep user-declared `ChanRx` types in
  a different module from code using the standard endpoint. A same-name
  collision can trigger a consume error in std before code generation.

### Correction after publication

The original notes listed negative test matching as an open issue.
[Follow-up verification](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/docs/plans/295-oracle-release-v0-1.md#L267)
found the fix already present in earlier versions.

## Artifacts

The release preserves the executable archives used for package acceptance:
`nova-oracle-0.1.15-linux-x86_64.tar.gz` and
`nova-oracle-0.1.15-windows-x86_64.zip`. Both were built from
[1f99ebef](https://github.com/nv-lang/nova/commit/1f99ebef065e7cb3aad34e3804a7b303fcef9237), "Finalize public limitations and disclose the advisory MSVC process failure" (2026-12-14).
The Windows archive comes from the
[official packaging run](https://github.com/nv-lang/nova/actions/runs/49276521533).
The Linux archive was built with the official Docker release recipe in the
recorded pre-tag run `pretag-1f99ebef0`.

Later release commits change only documentation and CI guards. Compiler,
CLI, LSP, std, runtime, dependency locks, licenses and packaging inputs have
identical Git objects. The source archive records the
[release tag](https://github.com/nv-lang/nova/tree/oracle-v0.1.15);
the executable build commit is intentionally recorded separately.

[Canopus package acceptance](https://github.com/nv-lang/nova/blob/af3a06ce5962df1976bde3b2dd95cd50e35e2edc/docs/dev/oracle-release-notes-v0.1.15.md#L175-L177)
on Linux and Windows recorded 66 passes,
no failures and six skips. The checks included detached task completion.
The release kit and stdio asset checks also passed.

The source archive is `nova-oracle-0.1.15-src.tar.gz`. One `SHA256SUMS`
covers all three archives. After download, run `sha256sum -c SHA256SUMS`.
Tagged packaging builds verify the release recipe; they do not replace the
already accepted executable archives with untested rebuilds.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.14...oracle-v0.1.15)
