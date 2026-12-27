<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Carina changelog

This journal tracks the `novac` command, accepted Nova source and generated program behaviour.
It follows [Keep a Changelog 2.0.0](https://keepachangelog.com/en/2.0.0/) and
[Semantic Versioning](https://semver.org/spec/v2.0.0.html) with a
[0.2.x alpha exception](../docs/dev/engineering-conventions.md).
Until 0.3.0, patch versions may add features or break compatibility.
Pin the compiler and standard library together.

## [Unreleased]

## [0.2.4] - 2026-12-19

Carina 0.2.4 checks resource ownership on every exit from a consuming
method and tracks whether calls can safely cross fiber boundaries.
This alpha also adds batch C generation, callable record fields and
more precise handling of typed errors.

### Upgrading

- Use the 0.2.4 compiler and bundled standard library together.
  Carina 0.2.3 cannot parse the new `consume @` statements in the
  library directly. Compatibility can change between
  [0.2.x releases](https://github.com/nv-lang/nova/blob/carina-v0.2.4/docs/dev/engineering-conventions.md).
- In a consuming method, either transfer the receiver to another
  consuming method or dispose of its owned fields and finish with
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

Carina 0.2.4 checks resource ownership on every exit from a consuming
method and tracks whether calls can safely cross fiber boundaries.
This alpha also adds batch C generation, callable record fields and
more precise handling of typed errors.

### Upgrading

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

### Changed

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

### Fixed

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

### Added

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

### Known issues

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

[Downloads and verification](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.4).

## [0.2.3] - 2026-12-02

Carina 0.2.3 is the first Carina alpha with a native Linux x86_64
compiler alongside Windows x86_64. Both builds use the tagged source
and can regenerate their own C without running Oracle. This release adds
cancellable scopes, ownership transfer to child tasks and array spreads.

### Upgrading

- Extract the archive for your platform into a new directory. Use its
  `std/src` with the matching compiler. From the extracted directory,
  set `export NOVA_STD_PATH="$PWD/std/src"` on Linux or
  `$env:NOVA_STD_PATH = Join-Path $PWD 'std/src'` in PowerShell.
- Use `./novac check hello.nv` and `./novac emit hello.nv` on Linux
  or `.\novac.exe check hello.nv` and `.\novac.exe emit hello.nv` on
  Windows. Supply one entry file per emission. Check the exit status
  before compiling the output with a separate C toolchain.
- Review effect declarations when adopting the new library. Printing
  uses `Io`, network cleanup uses `Net` and child-process cleanup uses
  `Proc`. Keep strict effect checks on Oracle.

### Changed

- **Breaking:** The [Carina build driver](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/nova-driver/src/main.rs#L85-L101)
  rejects `--strict-effects` before or after `build`. Previous versions
  silently ignored it. The standalone `novac` compiler does not implement
  strict effect checking.
- **Breaking:** The bundled [prelude](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/prelude/runtime.nv#L80-L95)
  declares `Io` on `print` and `println`. Cleanup methods for
  [TCP](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/net/tcp.nv), [UDP](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/net/udp.nv),
  [child processes](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/os/proc.nv) and [pseudo-terminals](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/os/pty.nv)
  now declare their effects.
- The [0.2.2 ZIP](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.2) combined selected
  changes with an older source base. Both 0.2.3 archives ship compilers
  built from [the release revision](https://github.com/nv-lang/nova/commit/c1f65b007f70863b4b35bff36d525a45aa04c7b1) through an intermediate
  compiler generated by 0.2.2. Neither build ran Oracle.

### Fixed

- A [typed failure handler](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/with_lambda/pos_3.nv) runs once for a
  matching timeout and receives [the thrown error](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/with_lambda/pos_7.nv).
  Execution resumes after the handler. Previously
  the handler could run twice and skip the following statement.
- An [interrupted wait](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/concurrency/supervised_cancel_direct_body_test.nv)
  stops the rest of the cancelled scope's body. A [value-returning scope](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/supervised_value/pos_1.nv)
  waits for child tasks before returning. [Effect handlers](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/fiber_tls/pos_1.nv)
  stay with their fiber when it resumes on another worker.
- [Rebinding a name](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/rebind_cname/pos_1.nv) can read its previous
  value without generating colliding C names. Fields, method names and
  named arguments in an [initializer](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/self_init/pos_1.nv) no longer
  trigger false self-reference errors.
- [Temporary records](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/recv_temp/pos_1.nv) can receive methods that
  take a pointer. Carina saves the temporary before passing its address.
- An [unsupported call](https://github.com/nv-lang/nova/tree/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/refused_call_positions) now
  produces a diagnostic at the failing call. Chained method calls avoid
  repeated errors for the same missing method.

### Added

- The Windows and Linux binaries now include features that were in the
  0.2.2 source tag but absent from its ZIP. [`novac emit --target-os`](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/src/main.nv#L574-L612)
  selects `windows`, `linux` or `macos` for conditional compilation.
  Carina also accepts [text-only backtick and tagged literals](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/spec_tests/conformance/standalone/carina_text_backtick_tag.nv).
- [Supervised scopes](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/supervised_cancel/pos_1.nv) support cancellation
  tokens and linked cancellation. A value-producing scope returns
  `Finished(value)` or `Aborted`. Timed scopes can supply an
  `on_timeout` closure.
- [`spawn consume`](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/spawn_consume/pos_1.nv) moves one or more
  resources into a child task. The child cleans up remaining resources
  in reverse order. [Explicit consumption](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/spawn_consume/pos_2.nv)
  prevents a second cleanup.
- Functions can call [function-typed parameters](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/fn_type_param/pos_1.nv).
  Supported [effect handlers](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/with_lambda/pos_1.nv) accept closures
  that capture local state.
- Array literals accept [spreads](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/spread/order.nv). Each source
  expression runs once in written order. [Empty arrays](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/empty_vec/pos_1.nv)
  use the expected type, and [bare `None`](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/none_elem/pos_1.nv) can
  take its type from an earlier element or an explicit annotation.
  Annotate the array if its first element is `None`.
- Carina compiles [`loop` with `break` and `continue`](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/loop_stmt/pos_1.nv)
  and [`()` in expression bodies](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/novac/fixtures/unit_expr_body/pos_1.nv).
- The bundled library adds [`io.read_line`](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/io/core.nv#L186),
  an optional [`fs.read` buffer size](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/fs/fs.nv#L440)
  (8192 bytes by default), [fused multiply-add](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/math/fma.nv)
  and [`StringBuilder.append` for `u64`](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/std/src/runtime/string_builder.nv).
  Library declarations can cover more operations than Carina can emit.

### Known issues

- The Windows Clang trial passed **65 of 118 examples**. The baseline
  was an Oracle-built Carina at [fd75b53e6](https://github.com/nv-lang/nova/commit/fd75b53e641ba805df03b049a347415101395dcf)
  with 63 passes. The two additional passes were [array spread](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/examples/basics/demo.nv)
  and [pattern matching with `None`](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/examples/tour/patterns.nv).
  No previously passing example regressed and no internal compiler error
  occurred.
- **None of 19 package entries passed** in that trial. Eighteen used
  unsupported language features and one had a dependency failure.
  Full Linux package coverage and MSVC support remain unverified.
  Use `check` and `emit` with the standalone compiler. It has no
  `novac build` or `novac test` command.
- The [Windows verification baseline in this tag](https://github.com/nv-lang/nova/blob/c1f65b007f70863b4b35bff36d525a45aa04c7b1/scripts/guards/carina-bootstrap-c.baseline)
  still pins 0.2.1. Use the platform-specific values below to verify
  the 0.2.3 compiler's C output.

[Downloads and verification](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.3).

## [0.2.2] - 2026-11-04

Carina 0.2.2 is a Windows x86_64 alpha. It fixes compiler crashes
on anonymous records and adds support for simple C function declarations,
standalone blocks and inclusive ranges. The published compiler combines
selected changes with the 0.2.1 source base. The release tag also
contains features outside the Windows binary.

### Upgrading

- Extract the ZIP into a new directory and use the bundled `std` tree.
  The ZIP omits the PowerShell setup script shipped with 0.2.1.
  In PowerShell, run the following from the extracted directory,
  replacing `hello.nv` with the path to your own file.

```powershell
$env:NOVA_STD_PATH = Join-Path $PWD 'std/src'
.\novac.exe check .\hello.nv
.\novac.exe emit .\hello.nv
```

- If your scripts use the [Windows build driver](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/nova-driver/src/carina_build.rs#L20-L26)
  from the release tag, it still selects 0.2.1. Invoke the extracted
  `novac.exe` directly to check files or emit C with 0.2.2. Compiling
  the C into a native program requires a separate toolchain and runtime.

### Removed

- **Breaking:** The archive no longer provides `setup-env.ps1`.
  Scripts that previously loaded it must set `NOVA_STD_PATH` explicitly
  when running outside the extracted directory.

### Changed

- The Windows build used the published [0.2.1 compiler](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.1)
  to generate C. The driver compiled it with Clang in development mode
  without running Oracle. The [build manifest](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/doc/tasks/135-proverit-obedinennye-ispravleniya-0-3-na/evidence/seed-combined/MANIFEST.md)
  lists the files taken from the base revision and the changes applied
  to them. Its local candidate label predates publication.
- The [tagged source](https://github.com/nv-lang/nova/commit/9a78d29d6f2c301032f849ad472b9acb5b956ddf) also includes
  [target OS selection](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/spec_tests/conformance/standalone/cfg_target_os_item.nv),
  [text-only backtick and tagged literals](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/spec_tests/conformance/standalone/carina_text_backtick_tag.nv)
  and driver support for [dependencies](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/nova-driver/src/program.rs)
  and [embedded files](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/nova-driver/src/embed_stage.rs).
  These changes are outside the compiler backports listed for this ZIP.

### Fixed

- The compiler infers the type of an anonymous record from the expected
  result of a [match arm](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/anon_ctor/pos_1.nv) or the argument of a
  [wrapper constructor](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/anon_ctor/pos_3.nv). Both cases previously
  triggered an internal compiler error.
- Types declared with [`consume value priv`](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/marker_order/pos_1.nv)
  in that order retain their fields and methods. Previously a call to
  an existing method could fail with a missing-method diagnostic.
- The parser distinguishes a [scoped consume binding](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/consume_scope_name_init/pos_1.nv)
  such as `consume f = b { ... }` from a record constructor. A record
  returned at the end of a block can start with [`@x` or `...base`](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/ctor_tail_forms/pos_1.nv).
- Unsupported [`defer` statements](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/defer_stmt/neg_1.nv) and
  [function-valued fields](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/fn_type_field/neg_1.nv) now get specific
  diagnostics. A function-valued field could previously crash the compiler.

### Added

- Carina accepts [free C functions with scalar signatures](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/extern_decl/pos_1.nv)
  such as `extern "C" fn abs(v i32) -> i32` and emits calls using the
  declared C symbol. [`extern "nova"`](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/extern_decl/neg_1.nv)
  declarations remain unsupported.
- A [standalone block](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/bare_block/pos_1.nv) can introduce local
  bindings and update a variable from the enclosing scope.
- A [`for` loop over an inclusive range](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/for_inclusive/pos_1.nv)
  visits the upper bound. Summing `0..=4` yields 10.

### Known issues

- [Program emission](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/docs/plans/221.1-bug-sweep.md#L2374) can fail
  with an internal error for a relative entry path when `NOVAC_SELF_PATH`
  is set. The recorded workaround runs from the parent directory and
  includes the source tree's directory name in the entry path.
- The [six focused examples](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/doc/tasks/135-proverit-obedinennye-ispravleniya-0-3-na/evidence/probes-green.txt) that
  [failed on 0.2.1](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/doc/tasks/135-proverit-obedinennye-ispravleniya-0-3-na/evidence/probes-red.txt) all built and ran.
  In the [broader trial](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/doc/tasks/135-proverit-obedinennye-ispravleniya-0-3-na/evidence/table-118.tsv), 62 of 118 examples
  passed, the same count as before. The [test report](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/doc/tasks/135-proverit-obedinennye-ispravleniya-0-3-na/report.md)
  records a modified driver for that trial. These figures do not establish
  compatibility with the unmodified driver or the full package collection.
- This release ships no Linux executable or standalone `novac build`
  or `novac test` command. The compiler build ran without Oracle, while
  [repository CI](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/.github/workflows/nova-gate.yml) still used Oracle
  for compatibility checks.

[Downloads and verification](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.2).

## [0.2.1] - 2026-10-19

Carina 0.2.1 ships a new Windows x86_64 compiler for rebuilding
Carina from its own source. The published `novac.exe` can regenerate
the same C source used to build it without running Oracle. The
post-release check compared generated C only. Native executable
reproducibility remains unverified.

### Upgrading

- Extract the new ZIP into a separate directory. In PowerShell, run
  `. .\setup-env.ps1` from that directory to point `NOVA_STD_PATH` at
  the matching library. The [command line](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/novac/src/main.nv#L529-L540)
  stays the same. Use `.\novac.exe check .\hello.nv` to check a file
  and `.\novac.exe emit .\hello.nv` to print C.
- If your build uses Carina to compile itself, update the ZIP and
  [seed descriptor](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/seed-descriptor.json) together. The descriptor
  pins the compiler archive and [build source](https://github.com/nv-lang/nova/commit/3729abcce42ec2d94efc898ec6eafe91ff6210d5).
  The [release tag](https://github.com/nv-lang/nova/commit/ba173c19a0e8a8550a971b0db613f1805be4cfba) includes later documentation and
  tooling changes. The compiler and standard library sources match
  the build revision.

### Changed

- The Windows ZIP now includes `PROVENANCE.json` and `std/nova.toml`
  alongside the executable, library sources and setup script.
  The [build receipt](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/bootstrap-alpha-receipt.json) records the inputs,
  generated C, native compilation and smoke test results.
- The [generated C template](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/novac/src/emit_c/shell.tpl.c#L9772-L9779)
  now points errors in pseudo-terminal launch arguments and environment
  handling to the corresponding [`pty.nv` lines](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/std/src/os/pty.nv#L111-L115).
  This is the only change under `novac/src` since 0.2.0.

### Added

- The [source distribution](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/nova-carina-0.2.1-src.tar.gz) adds
  [Linux pseudo-terminal support](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/compiler-codegen/nova_rt/process.c#L1596)
  to the runtime. The existing `Command.start_pty` API can start a
  child with a controlling terminal, exchange input and output, resize
  the terminal and deliver Ctrl-C. See the [interactive example](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/examples/os/pty_session.nv)
  and [tests](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/std/src/os/pty/pty_test.nv). Windows continues to
  use ConPTY. The macOS implementation remains unverified.
- The tagged [`verify-seed` tool](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/scripts/tools/carina-gate.py#L29-L62)
  checks the bootstrap archive's SHA-256, platform, compiler stage
  and source revision against the supplied descriptor. Using Oracle
  as a starting compiler requires explicit opt-in and a reason.

### Known issues

- On Windows, [calls in arithmetic expressions](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/novac/fixtures/call_operands/pos_1.nv)
  can produce side effects in a different order under Carina and Oracle.
  The [recorded outputs](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/scripts/guards/novac-known-red-685.json)
  differ even though both programs exit successfully. Use separate
  bindings for calls whose order matters.
- The binary release is Windows x86_64 only. It contains no Linux
  executable, PDB files or native C toolchain. Carina still lacks
  `novac build` and `novac test`. Compatibility with the full examples
  and package collection remains unverified.
- The attached [original notes](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/release-notes.md) and build receipt
  predate the C comparison. The original build used
  [Oracle 0.1.0](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.0) to compile the first
  Carina executable (A). A emitted C and Clang compiled it into the
  published executable (B1). The build used Oracle GC headers and
  saved runtime libraries. The later check runs B1 directly.
  The [CI checks at this tag](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/.github/workflows/nova-gate.yml)
  still use Oracle.

[Downloads and verification](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.1).

## [0.2.0] - 2026-10-11

Carina 0.2.0 is the first public alpha of the Nova compiler written in
Nova. It can compile its own source, check Nova files and emit C.
The published executable runs on Windows x86_64.

> **Verification warning.** Both archives match `SHA256SUMS`. The attached
> bootstrap report was replaced on 2026-10-13 and fails that check.
> It describes a separate build with a different executable hash.
> It cannot establish how the published `novac.exe` was built.

### Added

- **Self-hosting.** The [compiler source](https://github.com/nv-lang/nova/tree/99756a8867f913bd6156ed10accf8a20edea00d1/novac/src) includes the
  lexer, parser, type checker and C backend. Carina can translate its own
  source to C for the next compiler build. A native C toolchain compiles
  and links the generated code.
- **Batch checking.** [`novac check`](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/src/main.nv#L589-L616)
  accepts one or more files. By default it checks them separately and
  prints one JSON object per compiler diagnostic. Set `NOVAC_UNIT=1`
  to group files in the same directory into a single module in argument order.
- **Exit codes.** A [batch](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/src/main.nv#L39-L60) returns the
  highest status across its inputs. Code `0` means success, `1` means
  the compiler rejected the input and `2` covers usage errors, unreadable
  files and invalid UTF-8. A [supervised compiler failure](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/src/main.nv#L493-L517)
  also exits with `2` and can report `E_NOVAC_ICE`.
- **C output.** [`novac emit`](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/src/main.nv#L670-L687) writes
  C to standard output for one entry file. Set `NOVAC_SELF_PATH` to the
  program source root to include modules reached through imports.
  Check the exit code before using redirected output as C source.
- **Language support.** The tagged examples cover [generic functions](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/fixtures/generic_call/pos_1.nv),
  [record variants](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/fixtures/record_variant/pos_1.nv),
  [matching on `Option` and `Result`](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/fixtures/match_applied_sum/pos_1.nv)
  and [iteration](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/fixtures/for_iter/pos_1.nv) over characters
  and user-defined iterators.
- **Embedded files.** [`embed("path")`](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/fixtures/embed/pos_1.nv)
  reads bytes at compile time. Relative paths start at the source file's
  directory. The [path check](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/src/main.nv#L241-L280) rejects
  files outside the project root.

### Known issues

- The [published checksum manifest](https://github.com/nv-lang/nova/releases/download/carina-v0.2.0/SHA256SUMS) lists the original
  `proof-and-accept-receipt.txt`. The [replacement report](https://github.com/nv-lang/nova/releases/download/carina-v0.2.0/proof-and-accept-receipt.txt)
  describes a reproduction using [Oracle 0.1.0](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.0).
  According to the replacement, the original run used a private Rust
  compiler. The original report is unavailable for independent review.
  The reproduced executable has SHA-256 prefix `f2b70da8`, while the
  published executable has prefix `b3df4607`.
  The [release audit](https://github.com/nv-lang/nova/blob/bebfc335fbe2313c3ffa7e4fe5c8e0ed7e61d731/docs/plans/repro/1881-carina-receipt/REPORT.md) documents the discrepancy. Avoid using
  the replacement report to verify the original bootstrap.
- Support for examples and external packages is incomplete. The
  [known differences from Oracle](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/divergences.allow)
  include vector capacity and ownership checks. Keep the compiler
  and bundled standard library together.
- The [CLI](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/novac/cli-divergences.allow) has no `novac build`
  command. Pass one entry file per `emit` invocation. Extra file
  arguments are ignored. This release has no Linux binary or Docker image.

[Downloads and verification](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.0).

[Unreleased]: https://github.com/nv-lang/nova/compare/carina-v0.2.4...HEAD
[0.2.4]: https://github.com/nv-lang/nova/compare/carina-v0.2.3...carina-v0.2.4
[0.2.3]: https://github.com/nv-lang/nova/compare/carina-v0.2.2...carina-v0.2.3
[0.2.2]: https://github.com/nv-lang/nova/compare/carina-v0.2.1...carina-v0.2.2
[0.2.1]: https://github.com/nv-lang/nova/compare/carina-v0.2.0...carina-v0.2.1
[0.2.0]: https://github.com/nv-lang/nova/tree/carina-v0.2.0
