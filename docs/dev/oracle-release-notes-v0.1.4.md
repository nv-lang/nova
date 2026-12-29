<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.4 (alpha)

Oracle 0.1.4 (alpha) fixes how the compiler selects sum constructors
and generates C for types and constants that share a name across modules.
Both desktop archives now include the Oracle compiler.

## Upgrading

- On Windows, update scripts that call `nova-compat.exe` to run
  `nova.exe`. Load the environment with `. .\setup-env.ps1` in PowerShell.
- On Linux, install Clang, CMake, Make and the Boehm GC development
  package (`libgc-dev` on Debian and Ubuntu). Extract the archive and
  run `source ./setup-env.sh` from its root.

## Removed

- **Breaking:** The [Windows ZIP](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L2250) drops `nova-compat.exe`
  and the Carina executable. The Rust-built Oracle CLI ships as `nova.exe`.

## Changed

- The [package sweep](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/scripts/guards/check-packages-sweep.sh)
  requires a successful exit, at least one passing test and zero failures.
  It allows 600 seconds per test and 900 seconds per package.
- In the [refreshed archives](https://github.com/nv-lang/nova/commit/1e02814e2bf28101c271b800002a87f6461f7bab "2026-11-11 — Allow configurable file read buffers and simplify grapheme counting"), `GraphemesIter.count()` uses
  a simpler loop. Counting still leaves the iterator available for reuse.

## Fixed

- Passing, storing or returning a [recursive sum](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/spec_tests/conformance/standalone/sum_lift_self_recursive_payload.nv)
  of the expected type preserves the value. The compiler previously
  wrapped it in another variant of the same sum.
- Bare [`Ok`, `Err` and `Some` calls](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/spec_tests/conformance/standalone/variant_by_expect_builtin_sums.nv)
  follow the expected `Result` or `Option` type even when a local sum
  declares the same constructor. A local sum still wins when expected.
- Type inference and C generation agree on the expected sum and check
  the variant name and argument count. [Payload-free variants](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/spec_tests/conformance/standalone/generic_sum_unit_variant_ctor.nv)
  such as `Flag.On` and `On` now work with an expected `Flag[int]`.
- [Qualified constants](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/spec_tests/conformance/standalone/qualified_export_const_collision/qualified_export_const_collision.nv)
  resolve through whole-module imports and aliases. Two modules can
  export `N` and each reference reads the correct value.
- The [C backend](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/compiler-codegen/src/codegen/emit_c.rs#L9705)
  keeps same-named value records such as `Output` distinct across modules,
  preserves fields in record literals and emits dependencies before
  generated types. This also fixes compilation of SQLite FFI code.
- [Value-enum methods](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/compiler-codegen/src/codegen/emit_c.rs#L64788)
  can match on `self` with either a value or pointer receiver.
- The [malloc](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/compiler-codegen/nova_rt/alloc.c) and
  [reference-counted](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/compiler-codegen/nova_rt/alloc_rc.c) runtimes
  now provide the GC pause snapshot function. Both report zero pauses,
  zero total time and zero maximum duration.
- The Linux archive includes the `nova` executable missing from the
  [0.1.3 download](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.3).

## Added

- In the [refreshed archives](https://github.com/nv-lang/nova/commit/1e02814e2bf28101c271b800002a87f6461f7bab "2026-11-11 — Allow configurable file read buffers and simplify grapheme counting"), `std.fs.read` accepts an optional
  `buffer_size` in bytes (default 8192). `read(p, buffer_size: 3)` still
  reads the entire file. A nonpositive size returns `ErrorKind.InvalidInput`
  before opening the file.

## Known issues

- Passing a fixed array where a slice is expected can fail during C
  compilation. Copy the elements into a slice explicitly.
  [Oracle 0.1.5](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.5)
  diagnoses this mismatch earlier.
- [Callback and effect checks](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L2282-L2285) can miss incompatible
  protocol callbacks and indirect effects. Review callback signatures
  and effects manually. Import `std.time.duration` when using `Time.now`.
- [Private standard-library types](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L1392) can still collide.
  Keep [FFI array declarations](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L1417) on one line to avoid skipped declarations.
- A [test filter](https://github.com/nv-lang/nova/blob/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9/docs/plans/221.1-bug-sweep.md#L1402) can match zero tests and still exit successfully.
  Check the pass count. A rare missed pipe wake-up can hang a run, so
  use an external timeout for pipe tests.

## Artifacts

On 2026-11-12 the three archives below were refreshed with
[standard-library changes](https://github.com/nv-lang/nova/commit/1e02814e2bf28101c271b800002a87f6461f7bab "2026-11-11 — Allow configurable file read buffers and simplify grapheme counting"). The compiler binaries and
[release tag](https://github.com/nv-lang/nova/commit/14bc6bb5ada52d4cfdd06dafa4d6781ea75fe4c9 "2026-11-11 — Remove obsolete system mbedTLS from Nova regression CI") stayed unchanged.
Use the attached archives for the updated file reader and grapheme
iterator. Checking out the tag gives the original standard library.

| Target | Archive |
|---|---|
| Linux x86_64 | `nova-oracle-0.1.4-linux-x86_64.tar.gz` |
| Windows x86_64 | `nova-oracle-0.1.4-windows-x86_64.zip` |
| Source | `nova-oracle-0.1.4-src.tar.gz` |

Download all three archives and `SHA256SUMS` to the same directory
and run `sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.3...oracle-v0.1.4)
