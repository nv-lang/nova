<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.5 (alpha)

Oracle 0.1.5 (alpha) catches incompatible array, slice and generic values
before generating C. It also adds a configurable file read buffer and
bundles a static garbage collector on Linux and Windows.

## Upgrading

- When a function expects a slice, copy the elements of a fixed array
  into a new slice. For a four-byte array, use the [tested form](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/tbd1_fixarr_slice_boundary_neg.nv#L17-L25)
  `ro boxed []u8 = [h[0], h[1], h[2], h[3]]`. In the reverse direction,
  check the length and construct the required fixed array explicitly.
- Match the type arguments of generic values to the destination.
  To convert a typed `[]int` to `[]u8`, check each value's range and
  convert the elements explicitly. Spreading the slice does not convert it.
- Review parameter defaults, fallback values and handler results for
  implicit narrowing. Use an explicit cast only when the conversion
  is intended. If tests expect `E_ARG_ELEM_TYPE_MISMATCH` for conflicting
  generic arguments, update them to expect `E7301`.

## Changed

- [`GraphemesIter.count()`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/unicode/graphemes.nv#L158-L165)
  now uses the standard iterator loop. It still counts the remaining
  grapheme clusters without consuming the iterator. The [regression test](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/unicode/graphemes_test.nv)
  counts three clusters in `a👩‍💻b` and then visits all three.

## Fixed

### Compiler

- **Breaking:** Passing a typed [fixed array to a slice parameter or
  a slice to a fixed-array parameter](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/compiler-codegen/src/types/mod.rs#L23798-L23832)
  now produces `E7301` at the Nova call site. Previously the mismatch
  could reach the C compiler. An array literal can still initialize a
  fixed array directly.
- **Breaking:** The checker rejects [incompatible generic arguments](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/n_user_generic_record_mismatch.nv)
  even when the outer type is the same. For example, a `Box[Dog]`
  cannot supply a `Box[Cat]`. [Typed slices and spreads](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/p1015_mono_reinterpret_positions_neg.nv)
  now produce `E7301` in assignments, calls, record fields and returns
  that would read the source bytes as a different element type.
  Untyped literals can still take their element type from context.
- **Breaking:** [Numeric checks](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/p1014_value_positions_neg.nv#L13-L38)
  catch implicit narrowing in parameter defaults, the right side of
  `??`, effect handler results, variadic arguments and calls with explicit
  type arguments. For example, passing a typed `int` to `pass[u8]`
  can produce `E_IMPLICIT_NARROWING`. [Incompatible records](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/p1014_wrong_record_positions_neg.nv)
  in fallback expressions and handler results produce `E7301`.
- For [generic argument mismatches](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/spec_tests/conformance/neg/n_vec_int_to_u32.nv), the earlier
  compatibility check now reports `E7301` in cases previously reported
  as `E_ARG_ELEM_TYPE_MISMATCH`. The affected calls were already invalid.

### Standard library and builds

- The [`Time` handler](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/time/duration/time_effect.nv#L138-L139)
  explicitly converts both clock readings to `i64` when constructing
  timestamps and monotonic time values.
- The [Unix Clang driver](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/nova-driver-support/src/native_build.rs#L569-L580)
  links the collector after the runtime objects that reference it.
  This fixes unresolved symbols when linking against static `libgc.a`.

## Added

- [`std.fs.read`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/fs/fs.nv#L437-L469) accepts an optional
  `buffer_size` in bytes. The default is 8,192. For example,
  [`read(p, buffer_size: 3)`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/std/src/fs/d323_mock_fs_rw_test.nv#L10-L22)
  still returns the entire file. The setting controls the temporary
  buffer, not the result length. Zero or a negative size returns
  `ErrorKind.InvalidInput` before the file is opened. With a nondefault
  size, the reader uses the regular file's length to reserve output
  space when metadata is available.

## Known issues

- A [typed loop variable](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L1376) does not enforce the same narrowing
  checks. With `src []int = [300]`, Oracle accepts `for x u8 in src`.
  Iterate using the original element type and check the range explicitly.
- [Function types with protocol parameters](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2282) can pass checking
  despite incompatible method requirements. Match callback signatures
  explicitly. [`forbid`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2283) and [`--strict-effects`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2284) can miss
  indirect effects. Review function values and method calls directly.
- [`Time.now()`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2285) can pass checking and fail during code generation
  without `import std.time.duration`. Add the import.
- An [assignment in a match arm](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L2419) can produce
  `E_MATCH_ARM_SEP_MISSING` even on separate lines. Put braces around
  the assignment or separate the arms with commas.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L1417) can be ignored. Keep each array
  on one line. If a [user type](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L1392) conflicts with an internal standard
  library name, rename the user type.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/plans/221.1-bug-sweep.md#L1402) can return success when it selects zero
  tests. Check the count in the summary.
- A [fiber that resumes on another worker](https://github.com/nv-lang/nova/blob/67075635122cadf3e05f4e06487032f1d567d8c6/docs/dev/tls-slot-audit.md#L12-L23)
  can lose its effect handler. Upgrade to [Oracle 0.1.6](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.6)
  or later for the migration fix.
- The [release test report](https://github.com/nv-lang/nova/blob/dc04bc4fde338173b7621968ad1dc561ec5f6572/docs/dev/oracle-release-notes-v0.1.5.md#L62-L78)
  lists inherited failures in display formatting, diagnostic locations,
  backtick output, serialization, string-to-byte conversion and Windows
  child process cleanup. Repeat timing-sensitive failures on an idle
  host. For MSVC error `C2099` in `p1418_exit_process_immediate`, use Clang.
- In the source archive, the [Carina shell check](https://github.com/nv-lang/nova/actions/runs/43796149281/job/133079133420)
  reports two generated differences in `shell.tpl.c` after the clock
  conversions. The [independent Carina build](https://github.com/nv-lang/nova/actions/runs/43796149309)
  passed. Use the packaged Oracle binaries to run this release.

## Artifacts

The [Linux and source](https://github.com/nv-lang/nova/actions/runs/43797852844)
and [Windows](https://github.com/nv-lang/nova/actions/runs/43796150755)
workflows built the archives from the [tagged commit](https://github.com/nv-lang/nova/commit/dc04bc4fde338173b7621968ad1dc561ec5f6572 "2026-11-16 — Declare Io in the generic sum constructor fixture").
The Linux package, Docker image and Windows package use static Boehm
GC 8.2.8 with `LARGE_CONFIG`. The Windows build uses MSVC Release
and includes Boehm and libatomic_ops notices in `THIRD_PARTY`.

| Target | Archive |
|---|---|
| Linux x86_64 | `nova-oracle-0.1.5-linux-x86_64.tar.gz` |
| Windows x86_64 | `nova-oracle-0.1.5-windows-x86_64.zip` |
| Source | `nova-oracle-0.1.5-src.tar.gz` |

Download all three archives and `SHA256SUMS` to the same directory
and run `sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.4...oracle-v0.1.5)
