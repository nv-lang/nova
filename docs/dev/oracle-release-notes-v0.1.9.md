<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.9 (alpha)

Oracle 0.1.9 (alpha) limits how long a program waits at shutdown when
detached fibers stop finishing. It also reports overdue sleep timers and
rebuilds stale garbage collector libraries on Windows.

## Upgrading

- If your process supervisor sees exit code 70, check stderr for
  `nova: pre-exit orphan drain` and save the following runtime dump.
  A test can finish its assertions and still fail during shutdown.
- Set `NOVA_ORPHAN_DRAIN_GIVEUP_SECS` to a positive number of seconds
  to adjust the wait. Set it to `0` to restore the previous unbounded
  wait. Changing `NOVA_ORPHAN_DRAIN_GRACE_SECS` or
  `NOVA_WATCHDOG_DUMP_SECS` alone does not disable the exit limit.

## Fixed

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
  [follow-up investigation](https://github.com/nv-lang/nova/commit/e304057d2f42e0cfbfcfc9d2ddbc48ba90dfb0ed "2026-11-28 — registry: 2046 final verdict (std json perf, freeze-clock artifact retracted); row 2049")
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

## Added

- The [driver](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/driver.c#L291-L313) warns on
  stderr when the earliest armed sleep timer is more than five seconds
  overdue. The warning includes the deadline, current time, delay and
  timer count. It appears at most once every five seconds. The check runs
  on the driver thread between polls, so it cannot report a stall while
  that thread remains blocked in a poll.

## Known issues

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

## Artifacts

Built from the tag commit
[`75ece6731`](https://github.com/nv-lang/nova/commit/75ece6731f9f438c9c2ec6de8648084d707fdce1 "2026-11-28 — Release 0.1.9: version bump and release notes")
by the release workflows
([`oracle-release-linux`](https://github.com/nv-lang/nova/actions/runs/46107034203),
[`windows-oracle-package`](https://github.com/nv-lang/nova/actions/runs/46160314521)).

- `nova-oracle-0.1.9-linux-x86_64.tar.gz` — Linux toolchain (nova + std + runtime + GC)
- `nova-oracle-0.1.9-windows-x86_64.zip` — Windows toolchain
- `nova-oracle-0.1.9-src.tar.gz` — source archive
- `SHA256SUMS` — checksums of the three archives; verify from the directory
  holding the manifest and the archives: `sha256sum -c SHA256SUMS`

SHA256:

```
b9ceee801681e452d6c4650b6c04212a74a53056f1748bb0927b9c1839945e78  nova-oracle-0.1.9-linux-x86_64.tar.gz
4142353d4450083b593ca8e098ef22b23731883413e9b83270645ecb7f5766e6  nova-oracle-0.1.9-src.tar.gz
60b97b5653a0e073511b368e694494a34b8e2c251824836264da5e538f8c7522  nova-oracle-0.1.9-windows-x86_64.zip
```

The release checks passed all four version tiers. The optional MSVC
job reported the known `C2099` error. The release candidate passed 109 of 109 [nova-compress](https://github.com/nv-lang/nova-compress)
checks on Linux. Linux runs with one to three test jobs finished without
triggering the shutdown limit. On Windows, a [Canopus](https://github.com/nv-lang/canopus)
hub with about 75 restored sessions ran for over 37 minutes with a
working set of about 980 MB and a clean collector log.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.8...oracle-v0.1.9)
