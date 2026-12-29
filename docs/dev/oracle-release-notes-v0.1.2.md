<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.2 (alpha)

> **Not recommended for installation.** The Linux archive lacks the compiler.
> On Windows, `nova.exe` runs Carina and `nova-compat.exe` runs Oracle.
> [Oracle 0.1.4](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.4)
> ships Oracle as the default compiler on both platforms.

Oracle 0.1.2 fixes shutdown hangs involving child-process pipes and
C compilation failures involving generic types, channels and detached
tasks. A separate race can still leave the main fiber waiting.

## Upgrading

- If you index the result of `str.split` or `str.rsplit`, iterate with
  `for part in text.split(sep)`. Collect the parts into a list first
  if you need indexed access.
- For a generic record literal, write `Holder { id: "a", input: "b" }`.
  The compiler infers the type argument from the fields. Keep
  `Holder[str]` in type annotations.
- Keep external timeouts for programs that communicate through pipes.
  If you set `NOVA_ORPHAN_DRAIN_GRACE_SECS=0`, the runtime skips the
  cancellation retries described below.

## Changed

- Reading `x[i]` on a known type without an `@index` overload now
  produces [`E_NO_INDEX_IMPL`](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/neg/iter_no_index_impl_neg.nv)
  at the expression. Indexing a split iterator could previously cause
  an internal compiler error during C generation.
- Explicit type arguments on a [record literal](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/neg/generic_turbofish_record_lit_neg.nv)
  now trigger `E_GENERIC_TURBOFISH_LIT` with the correct construction
  syntax. Earlier versions reported a missing statement separator.

## Fixed

- When shutdown stalls waiting for detached tasks, the runtime
  [repeats cancellation](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/compiler-codegen/nova_rt/fibers.h#L3276-L3336)
  after each grace period with no change in the pending task count
  (10 seconds by default). This reaches workers that started waiting
  after the first cancellation. The runtime also [wakes blocked workers](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/compiler-codegen/nova_rt/runtime.c#L2690-L2717)
  directly so they can recheck whether a pipe operation finished.
  The [regression test](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/item19_child_pipes_exit.nv) runs 40 child
  processes in succession and checks that the program exits on its own.
- [Generic sums with mixed payloads](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/enum_str_payload_mixed_variants.nv)
  now compile with both qualified and bare constructors. For example,
  `Output[int]` can carry an integer in `Send` and a string in `Log`.
- A protocol method returning `Option[S]` can determine `S` even when
  no argument directly supplies its type. This fixes invalid C in
  generic calls with [record](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/protocol_option_bound_infer_record_state.nv)
  or [sum](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/protocol_option_bound_infer_sum_state.nv) state, including
  calls compiled together from separate test files.
- A [`detach consume` block](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/detach_consume_match_arm_captured_binding.nv)
  in one match arm no longer prevents another arm from capturing the
  same binding. Both alternatives now compile.
- [Channels carrying records, options or results](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/spec_tests/conformance/standalone/chan_nested_mono_payload.nv)
  now compile. The C backend orders type definitions correctly and
  declares types referenced through pointers before their first use.

## Added

- Set [`NOVA_DIAG_ITEM19_R3=1`](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/compiler-codegen/nova_rt/fibers.h#L845-L860)
  to trace when the main fiber waits and wakes. Events appear on
  standard error with the prefix `[r3]`. Unset the variable to disable
  tracing. Any nonempty value, including `0`, enables it.

## Known issues

- A [scheduler race](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/compiler-codegen/nova_rt/nova_sched.h#L294-L310)
  can still overwrite a wake-up as the main fiber starts waiting.
  A program can hang before reaching shutdown, outside the scope of
  the cancellation fix.
- Constructors without payloads in generic sums can still fail to
  compile. The mixed-payload fix covers constructors with arguments.
- The bundled Carina compiler can stop with an internal error while
  resolving a [synthesized display operation](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/novac/src/sem/channel.nv#L812-L814).
  On Windows, invoke Oracle with `nova-compat.exe` for affected builds.

## Artifacts

The source archive matches the [tagged commit](https://github.com/nv-lang/nova/commit/a0f2c9d717a05c3698b75345fb79f14dcfd4b810 "2026-11-03 — Merge branch 'fix/registry-012-final': registry rows 1951/1952 + E_GENERIC_TURBOFISH_LIT neg pin (CI tier-loop)").
The [Oracle CLI manifest](https://github.com/nv-lang/nova/blob/a0f2c9d717a05c3698b75345fb79f14dcfd4b810/nova-cli/Cargo.toml#L1-L4) still lists
0.1.0. Use the archive checksums to identify this build.

| Archive | Contents |
|---|---|
| `nova-oracle-0.1.2-linux-x86_64.tar.gz` | Standard library and runtime sources only |
| `nova-oracle-0.1.2-windows-x86_64.zip` | Carina, Oracle (`nova-compat.exe`) and `nova-lsp.exe` |
| `nova-oracle-0.1.2-src.tar.gz` | Tagged source tree |

Download all three archives and `SHA256SUMS` to one directory and run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.1...oracle-v0.1.2)
