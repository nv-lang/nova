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
[0.2.0]: https://github.com/nv-lang/nova/tree/carina-v0.2.0
