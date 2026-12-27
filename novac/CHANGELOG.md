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

### Changed

- **Breaking:** A consuming method that leaves its receiver owned on an exit path can now fail the [ownership check](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec/decisions/02-types.md#L6539). Cleanup methods must still discharge owned fields.

### Fixed

- Interpolation preserves earlier values when a later conditional changes a binding. Large `u64` and `uint` values print without sign loss.
- Error handlers distinguish tuple components with different declared types even when their C layouts match. A user-defined `TimeoutError` no longer collides with the runtime type in a file without a module declaration.
- Selective imports bring in the defining module’s functions. Effect signatures can refer to a type declared in a later file of the same module.
- A local `on_timeout` runs before an enclosing `Fail` handler. Direct `with` handlers stay within their installation scope.
- Generic specialization follows local calls discovered inside specialized functions. Types with the same name in different modules get distinct generated C names.
- A supervised block cancelled before it starts skips its body and retains cleanup obligations.

### Added

- `novac emit` accepts multiple input files. Each output has `// novac:unit` and `// novac:unit-end` markers. The exit status reflects the most severe failure across inputs.
- Raw pointers support bulk memory operations and `offset_from`. Existing `dist` calls continue to work.
- Programs can call function-valued record fields, pass record variants as arguments and compile declarations with `#stable` metadata.
- Consuming methods can explicitly end receiver ownership with `consume @`.
- Typed errors support nested generic specializations and rethrowing with the original error type.
- Programs can use Unicode scalar escapes in character literals, read-only record variant fields and conditional expressions in interpolation slots.

[Upgrade steps, limitations and build verification](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.4).
Earlier releases are listed in the [release archive](https://github.com/nv-lang/nova/releases).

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
[0.2.2]: https://github.com/nv-lang/nova/compare/carina-v0.2.1...carina-v0.2.2
[0.2.1]: https://github.com/nv-lang/nova/compare/carina-v0.2.0...carina-v0.2.1
[0.2.0]: https://github.com/nv-lang/nova/tree/carina-v0.2.0
