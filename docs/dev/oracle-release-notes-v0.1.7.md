<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.7 (alpha)

Oracle 0.1.7 (alpha) fixes missed wake-ups and early timeouts and
tightens checks on function values. **Use [0.1.8 or later](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.8)**
to avoid two regressions confirmed after publication.

> **Update of 2026-11-28.** On Windows, [unbounded heap growth](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L394)
> can exhaust memory within minutes. On Linux, [cancelling a child
> process during launch](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L398) can terminate the caller's entire
> process group. Rebuild affected programs with the corrected runtime.

## Upgrading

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

## Removed

- **Breaking:** The runtime ignores these diagnostic switches.

  `NOVA_DIAG_791`, `NOVA_DIAG_656`, `NOVA_DIAG_M456`, `NOVA_DIAG_P259`,
  `NOVA_DIAG_P259_DL`, `NOVA_DIAG_ITEM19_R3`, `NOVA_DIAG_DEADLINE_OVERRUN`,
  `NOVA_TRACE_BUSY_YIELD_SLEEP`, `NOVA_GC_PAUSE_DIAG`, `NOVA_GC_SLOT_PROBE`,
  `NOVA_TIMER_METRICS`, `NOVA_WATCHDOG_WORKER` and `NOVA_SPAWN_POOL_DIAG`.

## Changed

- **Breaking:** At shutdown, the runtime now makes an [early cancellation
  request](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/compiler-codegen/nova_rt/fibers.h#L3232-L3251) after one
  second if detached fibers are still running on other workers.
  `NOVA_ORPHAN_EARLY_CANCEL_MS` sets this delay in milliseconds. Zero
  disables the early request. The [periodic retry](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/compiler-codegen/nova_rt/fibers.h#L3286-L3303)
  still defaults to ten seconds without a change in the pending count.
  Setting `NOVA_ORPHAN_DRAIN_GRACE_SECS=0` disables both requests.
  Neither interval sets a hard exit deadline.

## Fixed

### Compiler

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

### Runtime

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

### Tools

- On timeout, [`nova test`](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/nova-driver-support/src/process.rs#L5-L81)
  targets the test's process group on Unix and uses `taskkill /T /F`
  on Windows. After termination it waits up to five seconds to reap
  the direct child.
- On Windows, [local fallback builds](https://github.com/nv-lang/nova/blob/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3/nova-driver-support/src/native_runtime.rs#L915-L924)
  of the Boehm collector enable `LARGE_CONFIG` and `NO_MSGBOX_ON_ERROR`.
  This raises the heap section limit and prevents a fatal error dialog
  from blocking unattended builds.

## Known issues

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

## Artifacts

The [Linux and source](https://github.com/nv-lang/nova/actions/runs/45832811435)
and [Windows](https://github.com/nv-lang/nova/actions/runs/45833304667)
workflows built the archives from the [tagged commit](https://github.com/nv-lang/nova/commit/2c68909fa8b4b7101e0d5dde957bf0f2dc6d6ea3 "2026-11-26 — Release notes 0.1.7: extend the row 2031 item with the direct extern &quot;C&quot; carrier").
Download all three archives and `SHA256SUMS` to the same directory
and run `sha256sum -c SHA256SUMS`.

- `nova-oracle-0.1.7-linux-x86_64.tar.gz` — Linux toolchain (nova + std + runtime + GC)
- `nova-oracle-0.1.7-windows-x86_64.zip` — Windows toolchain
- `nova-oracle-0.1.7-src.tar.gz` — source archive

### SHA-256

```
ea6d4c1e37e78798d34028cc366db260ddfb8207522c28b4a38e71922825437f  nova-oracle-0.1.7-linux-x86_64.tar.gz
7eb7094802ab6d1fdbbca9ed9f991575741788cdd1f8ebc3fa6b20fff53a5af5  nova-oracle-0.1.7-src.tar.gz
fdd51aa1d4e4f172fb78798d98ffd287acbb2fc4f3b8f3cf72fa8f5ca4b30664  nova-oracle-0.1.7-windows-x86_64.zip
```

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.6...oracle-v0.1.7)
