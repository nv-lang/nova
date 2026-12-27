<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Carina 0.2.4 (alpha)

Carina 0.2.4 checks resource ownership on every exit from a consuming
method and tracks whether calls can safely cross fiber boundaries.
This alpha also adds batch C generation, callable record fields and
more precise handling of typed errors.

## Upgrading

- Use the 0.2.4 compiler and bundled standard library together.
  Carina 0.2.3 cannot parse the new `consume @` statements in the
  library directly. Compatibility can change between
  [0.2.x releases](https://github.com/nv-lang/nova/blob/carina-v0.2.4/docs/dev/engineering-conventions.md).
- In a consuming method, transfer the receiver, use an exhaustive
  `match consume @`, or dispose of its owned fields and finish with
  [`consume @`](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/standalone/t672_terminal.nv) in the type's defining module.
  Keep the actual resource disposal code. The statement ends ownership
  without running cleanup.
- If a call inside `spawn` now fails with `E_FIBER_UNSAFE_CALL`, check
  the functions and callbacks it invokes. Keep thread-bound operations
  on the original thread. Pass a callback that excludes `SameThread`
  and `Exclusive` when work must cross a fiber boundary.
- Rebuild generated C files together if several modules declare types
  with the same name. The generated names can change.
- If a JSON reader stores numbers as binary64, set
  `json_encode(value, safe_integers: true)` to retain the previous
  rejection of integers outside the safe range.

## Changed

- **Breaking:** [Receiver ownership](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec/decisions/02-types.md#L6197-L6209)
  must be discharged on every exit, including [early returns and branches](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/neg/t672_branch.nv).
  An empty consuming method can now fail to compile. Cleanup methods
  must still consume their owned fields.
- **Breaking:** The [fiber safety check](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/src/check/safety_rows.nv#L558-L588)
  follows indirect calls. A [wrapper around a thread-bound function](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/neg/p279_rows/row_transitive.nv)
  can now fail at the point where a child fiber calls it.
- **Breaking:** The bundled [JSON serializer](https://github.com/nv-lang/nova/blob/carina-v0.2.4/std/src/encoding/serde/json.nv#L118-L132)
  writes `int` and `u64` values as exact decimal numbers by default.
  With `safe_integers: true`, magnitudes above 9,007,199,254,740,991
  return `SerLossyInteger`.

## Fixed

- [Interpolation](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/standalone/interp_conditional.nv) preserves earlier values
  when a later conditional changes a binding. Large [unsigned values](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/standalone/p2500_unsigned_interpolation.nv)
  print without sign loss.
- Error handlers distinguish tuple components with different declared
  types even when their C layouts match. A user-defined `TimeoutError`
  no longer collides with the runtime type in a file without a module
  declaration.
- Selective imports bring in the defining module’s functions. Effect
  signatures can refer to a type declared in a later file of the same
  module. The compiler also resolves return types through chains of
  local expression-bodied functions declared later in the file.
- A [local timeout handler](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/standalone/r2342_on_timeout_precedence.nv) runs
  before an enclosing `Fail` handler. Direct `with` handlers stay
  within their installation scope. A supervised block cancelled
  before it starts skips its body and retains cleanup obligations.
- [Generic specialization](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/standalone/carina_d516_transitive.nv) follows local
  calls discovered inside specialized functions. Same-named types
  in [different modules](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/standalone/p2564/main.nv) get distinct C names.
- A failed initializer no longer triggers secondary errors at each
  [use of the affected binding](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/fixtures/std_method_body/neg_2.nv).

## Added

- [`consume @`](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/src/check/consume_receiver.nv#L34-L49) explicitly
  ends ownership of the receiver after its resources have been handled.
- [`novac emit a.nv b.nv`](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/src/main.nv#L872-L910) processes
  independent files in one invocation. Each result starts with
  `// novac:unit <path>` and ends with `// novac:unit-end <path>`.
  The exit status is the highest across inputs. Successful emission
  returns 0, rejected code returns 1 and unreadable input returns 2.
  Single-file output remains unframed.
- Programs can call [function-valued record fields](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/fixtures/fn_type_field/pos_1.nv),
  pass record variants as arguments and compile declarations with
  `#stable` metadata.
- Typed errors support nested generic specializations and
  [rethrowing the original error type](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/standalone/m2211_2065_rethrow_from_handler.nv).
  Statement handlers can explicitly exit with [`interrupt ()`](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/fixtures/with_lambda/pos_1.nv).
- Programs can use Unicode scalar escapes in character literals,
  read-only record variant fields and conditional expressions inside
  interpolation slots.
- In `unsafe` blocks, [raw pointers](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/src/check/unsafe.nv#L167-L186)
  support bulk copying, zeroing elements, filling bytes and comparing
  bytes. `offset_from` measures pointer distance. Existing `dist`
  calls continue to work in Carina.
- The bundled library adds [timed lock and semaphore operations](https://github.com/nv-lang/nova/blob/carina-v0.2.4/std/src/runtime/sync.nv),
  [Unicode normalization](https://github.com/nv-lang/nova/blob/carina-v0.2.4/std/src/unicode/normalize.nv) and
  [case folding](https://github.com/nv-lang/nova/blob/carina-v0.2.4/std/src/unicode/case.nv). [`json_canonical`](https://github.com/nv-lang/nova/blob/carina-v0.2.4/std/src/encoding/serde/json.nv#L444-L452)
  sorts object keys, preserves array order and exact integers, and
  rejects floating-point values.
- [File options](https://github.com/nv-lang/nova/blob/carina-v0.2.4/std/src/fs/fs.nv#L148-L152) can require a regular
  file or reject a symbolic link at the final path component.
  [`Ports.stdin` and `Command.start_with`](https://github.com/nv-lang/nova/blob/carina-v0.2.4/std/src/os/proc.nv#L214-L250)
  let a child process read from an open file.

## Known issues

- With [`NOVAC_SELF_PATH`](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/src/main.nv#L838-L850) set, `emit`
  builds one program from a single entry file. Passing multiple files
  in this mode exits with status 2. Unset the variable for batch emission.
- A [closure capturing mutable stack state](https://github.com/nv-lang/nova/blob/carina-v0.2.4/novac/src/pipeline/stack_closure_test.nv)
  can run locally but cannot escape through a return value.
- The Linux compiler rejects the `test … panics` syntax in the
  [bulk pointer test suite](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec_tests/conformance/d216_ptr_bulk_ops_174_5.nv#L94-L103).
  A standalone program using overlapping `copy_from` emits C successfully.
- The bundled standard library covers more features than Carina can
  compile. Calls to imported methods with inferred return types can
  fail type checking. Use an explicit return type where possible or
  build compatible programs with [Oracle](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.18).
- The [nova-compress 0.2.3 worker](https://github.com/nv-lang/nova-compress/tree/v0.2.3)
  was not retested in full after the record parser fix. Use its
  supported Oracle toolchain until compatibility is verified.

## Artifacts

The [release commit](https://github.com/nv-lang/nova/commit/60f15fba1c724fd7b00cb654f3ac9883ea3ebe00)
supplies all three archives. Download them with [`SHA256SUMS`](https://github.com/nv-lang/nova/releases/download/carina-v0.2.4/SHA256SUMS)
to one directory and run `sha256sum -c SHA256SUMS`.

| Download | Contents |
|---|---|
| [Linux x86_64](https://github.com/nv-lang/nova/releases/download/carina-v0.2.4/nova-carina-0.2.4-linux-x86_64.tar.gz) | Native `novac` and matching library |
| [Windows x86_64](https://github.com/nv-lang/nova/releases/download/carina-v0.2.4/nova-carina-0.2.4-windows-x86_64.zip) | Native `novac.exe` and matching library |
| [Source](https://github.com/nv-lang/nova/releases/download/carina-v0.2.4/nova-carina-0.2.4-src.tar.gz) | Release sources and pinned runtime dependencies |

The manual RC1 builds ran without Oracle. Linux used Clang. Windows used the [native build driver](https://github.com/nv-lang/nova/blob/carina-v0.2.4/scripts/tools/carina-native-build.py) with Clang and the MSVC x64 environment. Each binary archive contains `SOURCE-SHA` and `PROVENANCE.json` identifying the build inputs, executable and generated C. Repeated compilation reproduced the same C on each platform, including after unpacking the archives.

- Linux x86-64 generated C SHA-256 `5ff87d6507a2cdda865f90096a19a61a1f3f277598e2e9746606bafd980a408b`.
- Windows x86-64 generated C SHA-256 `f1010f599e750098f0569e20edd2063cc95e4fd4afaeec0f8eeb19de920dd287`. The bootstrap chain started with [Carina 0.2.3](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.3).

With one and four workers, six language fixtures passed on Linux and five on Windows. Three small [Canopus](https://github.com/nv-lang/canopus) programs also passed on Linux at both worker counts. These checks cover selected programs only.

[Full changelog](https://github.com/nv-lang/nova/compare/carina-v0.2.3...carina-v0.2.4)
