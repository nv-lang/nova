<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.8 (alpha)

Oracle 0.1.8 (alpha) fixes runaway heap growth on Windows and prevents
a cancelled process launch from terminating the caller's process group
on Linux. Rebuild applications with the 0.1.8 runtime to pick up both fixes.

## Fixed

- On Windows, the collector could retain unreachable objects when a
  worker switched from its native stack to a fiber stack. This affected
  both incremental and full collections. In one [0.1.7 incident](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L394),
  the heap reserved about 93 GB of virtual address space in roughly
  eight minutes before the program ran out of memory.
  The runtime now [registers native stacks](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/fiber_arena_win.c#L705-L752)
  for workers and the event loop thread, including workers that have
  yet to create their first fiber. It [scans those ranges](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/fiber_arena_win.c#L263-L291)
  alongside the main stack and fiber arenas. This preserves roots on
  threads without fibers while avoiding an extra scan by
  `GC_push_all_stacks`. The Linux collector path is unchanged.

  In the [Windows Clang test](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/repro/gc-2036-push-stacks/README.md#L18-L36)
  with 200 fibers and `NOVA_MAXPROCS=8`, the old incremental collector
  setup reached 42.8 GB in 80 seconds. With the fix, the heap stayed
  at about 45 MB over six minutes. A separate [stress test](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/repro/gc-2036-push-stacks/README.md#L37-L50)
  for premature collection completed all 320 runs with the fix.
- On Linux, cancellation could arrive during [`Command.run()`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L115-L125)
  before the operating system assigned a child PID. The runtime could
  then signal the caller's entire process group. It now [defers cancellation](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L243-L251)
  until launch succeeds and the child has a positive PID. A failed
  launch sends no signal to the caller's group.
- On POSIX, [process cleanup](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L655-L704)
  skips signals when the child ID is missing or invalid. If the child
  group has already disappeared, cleanup stops escalating. The
  [pseudoterminal exit handler](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L1651-L1664)
  also skips `waitpid` until it has a valid PID, so it cannot collect
  another child's exit status by mistake.

## Known issues

- Shutdown can [wait indefinitely](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L404) for a detached fiber blocked
  inside a nested scope. Stop long-lived tasks before leaving `main`
  or set an external timeout. [Oracle 0.1.9](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.9)
  adds a limit for stalled shutdowns.
- A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L389) can outlast a supervised
  deadline and leave later waits unbounded. A direct `extern "C"` call
  also occupies its worker. Keep these calls short or isolate them in
  a separate scope.
- On Windows, a [local collector build](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L393) can reuse an outdated
  `gc.lib` after build options change. Use the packaged library through
  `setup-env.ps1`. Oracle 0.1.9 checks the cached build options.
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
- Initializing a [`consume` field](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L399) with shorthand such as
  `Sess { g }` can leave cleanup active on the local binding and release
  the resource too early. Transfer it through a consuming parameter.
- A [fixed array](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2438) passed to a slice parameter can produce `E7301`.
  Copy the elements into a slice. A [shadowing initializer](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2535) such
  as `ro x = x + 1` can read zero instead of the outer value. Use a
  different name.
- In [`on_child_fail`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2660),
  reading `err.byte_len()` inside `while err is str` can return zero
  even when the child supplied a message. Narrow with `if err is str`
  before reading it.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1437) can be ignored, causing missing
  symbols at link time. Keep each array on one line. A [type name](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1412)
  such as `Slot` can conflict with a private standard library type.
  Rename the user type.
- [Callback checks](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2302) can miss incompatible protocol parameters.
  Use concrete parameter types and match signatures explicitly. [`forbid`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2303) and
  [`--strict-effects`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2304) can miss effects of indirect calls.
  This version has no runtime barrier for forbidden effects.
  Review callback bodies directly. If [`Time.now()`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2305) produces
  an unknown return type error, import `std.time.duration`.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1422) can exit successfully with zero tests.
  Check the summary count. [Timing tests](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L384) can fail under heavy
  load. Repeat them on an idle host.
- The [Windows test report](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/CHANGELOG.md#L220-L234) lists twelve
  Clang failures observed on 0.1.7. They were not remeasured for 0.1.8.
  MSVC can reject `p1418_exit_process_immediate` with `C2099`. Use Clang
  for that test.

## Artifacts

Built from the tag commit
[`dfea0dfd3`](https://github.com/nv-lang/nova/commit/dfea0dfd352c6a0e2a0d312606c9c553e8166425 "2026-11-27 — Release 0.1.8: version bump and release notes")
by the release workflows
([`oracle-release-linux`](https://github.com/nv-lang/nova/actions/runs/46051926399),
[`windows-oracle-package`](https://github.com/nv-lang/nova/actions/runs/46052150145)).

- `nova-oracle-0.1.8-linux-x86_64.tar.gz` — Linux toolchain (nova + std + runtime + GC)
- `nova-oracle-0.1.8-windows-x86_64.zip` — Windows toolchain
- `nova-oracle-0.1.8-src.tar.gz` — source archive
- `SHA256SUMS` — checksums of the three archives; verify from the directory
  holding the manifest and the archives: `sha256sum -c SHA256SUMS`

SHA256:

```
9dc80b4ff3f7d0bfda1568d18fe84c48d00a227a88a6dcee34c9ed9ef5ed47de  nova-oracle-0.1.8-linux-x86_64.tar.gz
42d8962920e5d9510f371027bd57ebe469ba0bc4e3869c6aba0414a6f8dbe1ec  nova-oracle-0.1.8-src.tar.gz
8d7622f5b530c0ebc3fb3c697d3636568b6eaaf382077226cbf4bd5b04868fb5  nova-oracle-0.1.8-windows-x86_64.zip
```

Before tagging, a [Canopus](https://github.com/nv-lang/canopus) hub
on Windows with about 20 restored sessions ran for 72 minutes. Its
working set stayed near 1.2 GB with no collector out-of-memory events.
On Linux, [nova-compress](https://github.com/nv-lang/nova-compress)
passed all [109 checks](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L398), including process termination scenarios.
The [standalone regression test](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/spec_tests/conformance/standalone/p2038_cleanup_kill0.nv)
covers cleanup after an external group termination and 120 launches
with a two-millisecond timeout. The timing race is intermittent.

The [package test script](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/scripts/guards/check-packages-sweep.sh#L45-L86)
builds the decoder worker from a sibling checkout when
`COMPRESS_WORKER_EXE` is unset. It runs the package's `src/*_test.nv`
files explicitly so the worker executable is not treated as a test.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.7...oracle-v0.1.8)
