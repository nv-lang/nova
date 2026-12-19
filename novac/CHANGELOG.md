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

[Unreleased]: https://github.com/nv-lang/nova/compare/carina-v0.2.4...HEAD
[0.2.4]: https://github.com/nv-lang/nova/compare/carina-v0.2.3...carina-v0.2.4
