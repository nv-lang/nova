<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.6 (alpha)

Oracle 0.1.6 (alpha) keeps effect handlers and finalizers available when
a fiber resumes on another worker. It also fixes a Windows garbage
collector hang and a missing header in split C builds of tests.

## Fixed

### Effect handlers and finalizers

- An effect call that suspended for I/O or sleep could resume with
  `unhandled effect Journal.write: no active handler`. Generated code
  now [looks up the handler on the current worker](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/handler_tls_after_migration.nv)
  at each dispatch. This prevents a resumed fiber from using the previous
  worker's empty slot or another fiber's handler.
- [Typed `Fail[E]` handlers](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/src/codegen/emit_c.rs#L31283-L31295)
  now travel with the fiber's saved handlers. Child fibers inherit them,
  and the garbage collector keeps them reachable. The program installs
  the registration function [before worker startup](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/src/codegen/emit_c.rs#L31094-L31104)
  so the main thread and workers register the same types in the same order.
- The runtime uses the current worker's storage for the active supervised
  scope, scheduler slot, error state and failure and interrupt stacks.
  The [runtime audit](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/dev/tls-slot-audit.md#L163-L180) covers
  `spawn`, `detach` and `parallel for`.
- After a [handler suspends](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/handler_iframe_after_migration.nv),
  `interrupt` can still reach the outer `with` block that owns the
  handler. A spawned fiber can take that route only when the target
  frame is on [its own stack](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/nova_rt/effects.c#L249-L258).
  An inherited frame on another stack uses the normal interrupt path.
  Intervening [`defer` blocks](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/nova_rt/effects.c#L276-L310)
  still run before the interrupt propagates.
- [`Application.register_finalizer`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/finalizer_after_migration.nv)
  no longer loses a finalizer registered after a fiber changes workers.
  Even on [a single worker](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/finalizer_after_local_resume.nv),
  resuming a child now preserves the caller's active handler frame and
  finalizer stack. The outer finalizer runs when its block exits.

### Windows runtime

- The collector could hang while scanning fiber stacks if a suspended
  thread held a C runtime lock. The runtime now reads
  [`NOVA_GC_SLOT_PROBE`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/nova_rt/fiber_arena_win.c#L322-L329)
  before installing the stack scanner. The scanner no longer reads the
  environment or writes debug output while other threads are suspended.

### Test runner

- With `NOVA_MULTI_TU=1`, [`nova test`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/src/test_runner.rs#L3188-L3203)
  now uses the same path-based name for the shared C header and the
  includes in generated source files. Previously the compiler could
  report a missing `_common.h` before linking, as in the
  [cross-effect throw test](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/spec_tests/conformance/standalone/repro_cross_effect_throw.nv).

## Known issues

- [Split C builds with MSVC](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/compiler-codegen/src/test_runner.rs#L410-L421)
  are unsupported. Use `--toolchain clang` or unset `NOVA_MULTI_TU`.
- [Protocol parameters in function types](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2282) can pass checking
  even if a callback requires methods its caller cannot supply. Match
  callback and protocol signatures explicitly.
- [`forbid`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2283) can miss calls through function values.
  [`--strict-effects`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2284) can miss effects of method calls on
  values. Review indirect calls and their declared effects directly.
- A [fixed array returned by a function](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2418) cannot be passed directly
  to a slice parameter. Copy its elements into a new slice.
- [`Time.now()`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2285) can pass checking and fail during code generation
  if its module is missing. Add `import std.time.duration`.
- An [assignment in a match arm](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L2419) can produce
  `E_MATCH_ARM_SEP_MISSING` even with one arm per line. Put braces around
  the assignment or separate the arms with commas.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L1417) can be ignored, causing missing
  symbols at link time. Keep each array on one line. If a [user type](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L1392)
  conflicts with an internal standard library name, rename the user type.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/plans/221.1-bug-sweep.md#L1402) can exit successfully with zero tests.
  Check the summary count. Repeat timing-sensitive failures on an idle host.
- The [0.1.5 test report](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/dev/oracle-release-notes-v0.1.5.md#L62-L78)
  lists inherited failures in display formatting, diagnostic locations,
  backtick output, serialization, string-to-byte conversion and Windows
  child process cleanup. No general workaround is known. For the MSVC
  `C2099` error in `p1418_exit_process_immediate`, use Clang.

## Artifacts

The annotated [0.1.6 tag](https://github.com/nv-lang/nova/tree/oracle-v0.1.6)
points to [one commit](https://github.com/nv-lang/nova/commit/67075635122cadf3e05f4e06487032f1d567d8c6 "2026-11-17 — Prepare Oracle 0.1.6 with fiber TLS migration fixes")
directly on top of 0.1.5. The Windows archive retains the Rust Oracle
CLI and Boehm GC 8.2.8 built as a static MSVC Release library with
`LARGE_CONFIG`. The [Linux release workflow](https://github.com/nv-lang/nova/actions/runs/44001508835)
built the Linux and source archives from the same commit.

| Target | Archive |
|---|---|
| Linux x86_64 | `nova-oracle-0.1.6-linux-x86_64.tar.gz` |
| Windows x86_64 | `nova-oracle-0.1.6-windows-x86_64.zip` |
| Source | `nova-oracle-0.1.6-src.tar.gz` |

Download all three archives and `SHA256SUMS` to the same directory
and run `sha256sum -c SHA256SUMS`.

In the original Windows x64 [Canopus](https://github.com/nv-lang/canopus)
comparison, restoring sessions under load lost journal records and
stalled the hub on 0.1.5. On 0.1.6 the same scenario completed all
1,024 records, 1,024 acknowledgements and four turns.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.5...oracle-v0.1.6)
