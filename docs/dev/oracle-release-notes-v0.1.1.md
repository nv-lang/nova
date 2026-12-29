<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.1 (alpha)

> **Not recommended for installation.** The Linux archive lacks the compiler.
> On Windows, `nova build` selects Carina. [Oracle 0.1.4](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.4)
> ships Oracle as the default compiler on both platforms.

Oracle 0.1.1 fixes incorrect pattern matching and generic type inference,
adds Linux pseudo-terminal support and closes one race in child-process
pipes. Programs using pipes can still hang under load.

## Upgrading

- On Windows, use `nova-compat.exe build` to keep building with Oracle.
  Keep both executables in the same directory. The new driver needs
  the compatibility CLI for commands such as `check` and `test`.
- For Carina builds, provide the pinned compiler ZIP through
  `NOVA_CARINA_SEED_ZIP` or allow the driver to download it.
  [`NOVA_CARINA_SEED_URL`](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/docs/guide/nova-cli.md) overrides the
  download location. The driver still verifies the pinned checksum.
- In tests using `mock_fs`, use `create_dir_all` to create missing
  parent directories, or create the parents before calling `create_dir`.

## Changed

- **Breaking:** The [Windows driver](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-driver/src/main.rs#L85-L128)
  routes `nova.exe build` to Carina. The [Oracle CLI](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-cli/src/main.rs)
  now ships as `nova-compat.exe`. The two compilers support different
  sets of programs.
- [SHA-256](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/crypto/sha256.nv) reuses one table of round
  constants. This reduces repeated work in unoptimized builds, including
  HMAC and PBKDF2 workloads.

## Fixed

- A [bare record variant](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/bare_record_variant_shadowed_by_sum_name.nv)
  keeps its sum type when another module declares a sum with the variant's
  name. This lets the PostgreSQL driver and [Polaris](https://github.com/nv-lang/nova-polaris) use their own `Message` names
  in one program.
- [Qualified variant patterns and literals](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/qualified_record_variant_vs_record_name.nv)
  use the owning sum even when a record has the same name. The generated
  code checks the variant tag and reads the correct payload fields.
- [Nested generic patterns](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/nested_generic_pattern_opt_payload.nv)
  such as `Some(Answer(reply))` now bind the actual payload. Previously
  `reply` could be null even when the match succeeded.
- [Record pattern bindings](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/text_import_pattern_bind.nv) keep their
  field types when a neighboring module imports a name such as `text`.
  [Retry logic](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/concurrency/retry.nv) now compares durations
  through public methods, avoiding access to a private field.
- [Protocol bounds](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/generic_protocol_bound_inference.nv) now supply
  type arguments when inferring a local binding such as
  `ro r = run_once(...)`. Keep explicit arguments when the inputs
  leave the type undetermined.
- A `for` loop can iterate directly over array literals containing
  [enum variants](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/for_in_enum_literal_pin/main.nv),
  [records](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/for_in_record_list_literal_pin/main.nv)
  or [nested arrays](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/for_in_list_of_lists_pin/main.nv).
- A [`match` expression](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/match_record_literal_arg.nv) can inspect
  a call containing record literals, including records inside arrays.
  The parser also accepts `if` expressions as call arguments.
- [Nested modules](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/nested_module_two_levels_pos.nv) can again declare
  their full package path. When compiling [embedded files](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/leak_ab_embed_import.nv),
  parameters in neighboring tests no longer change how the compiler
  resolves array element fields.
- In the [mock filesystem](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/fs/d323_dir_ops_test.nv),
  `create_dir` now returns `NotFound` for a missing parent.
  `create_dir_all` creates every directory along the path.
- [Pipe callbacks](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/compiler-codegen/nova_rt/process.c#L410-L435)
  clear the completed operation's registration before reporting completion.
  A late callback could previously erase the next operation's wake-up.

## Added

- On Linux, [`Command.start_pty`](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/os/pty.nv#L44-L60)
  starts a child with a controlling terminal. Programs can exchange
  terminal input and output, resize the terminal and send Ctrl-C.
  Windows continues to use ConPTY. The macOS path remains unverified.
- [`std.os.host_os()`](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/std/src/os/os.nv#L61-L64) reports the platform
  the running program was built for (`windows`, `linux`, `macos` or
  `unknown`). Selecting a compilation target leaves this value unchanged.
- The [Carina driver](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-driver/src/program.rs) stages multiple
  modules and external dependencies, resolves imports within the current
  package and copies [embedded assets](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-driver/src/embed_stage.rs).
  `NOVA_TARGET_OS` controls source file selection, with the host as default.
- The Carina compiler in the source tree adds [target-specific functions](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/spec_tests/conformance/standalone/cfg_target_os_item.nv),
  [simple scalar C declarations](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/novac/fixtures/extern_decl/pos_1.nv)
  and [anonymous record constructors](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/novac/fixtures/anon_ctor/pos_1.nv)
  whose type follows from context. The Windows driver uses a separately
  pinned compiler build.
- The inactive [Carina build path](https://github.com/nv-lang/nova/blob/31c8f60411aa67525e5e85c0e833b1d91499e0b6/nova-cli/src/carina_build.rs#L368-L388)
  in the compatibility CLI accepts `NOVA_WORKSPACE_ROOT`. The standalone
  Windows driver uses its own workspace discovery.

## Known issues

- Shutdown can still stall while workers wait on child-process pipes.
  Keep external timeouts. [Oracle 0.1.2](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.2)
  adds cancellation retries. A separate main-fiber wake-up race remains.
- Indexing the iterator returned by `str.split` can pass type checking
  and fail during C generation. Iterate with `for part in text.split(sep)`.
- Reassigning a `mut` parameter of a heap type only rebinds the local
  name. Return the replacement value and assign it in the caller.

## Artifacts

The source archive identifies [31c8f6041](https://github.com/nv-lang/nova/commit/31c8f60411aa67525e5e85c0e833b1d91499e0b6 "2026-11-02 — registry+ledger: row 1950 caveat in the canonical wording; time-ledger line for the shell regen")
as the tagged commit. Building native programs requires a C compiler.

| Archive | Contents |
|---|---|
| `nova-oracle-0.1.1-linux-x86_64.tar.gz` | Standard library and runtime sources only |
| `nova-oracle-0.1.1-windows-x86_64.zip` | Carina driver, Oracle (`nova-compat.exe`) and `nova-lsp.exe` |
| `nova-oracle-0.1.1-src.tar.gz` | Tagged source tree |

Download all three archives and `SHA256SUMS` to one directory and run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.0...oracle-v0.1.1)
