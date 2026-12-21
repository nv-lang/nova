<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Carina 0.2.4 (alpha)

This experimental release of Nova’s self-hosted compiler checks receiver ownership and supports more programs with typed errors, selective imports and interpolation.

## Upgrading

- Pin the compiler and bundled standard library together. During the [0.2.x alpha series](https://github.com/nv-lang/nova/blob/main/docs/dev/engineering-conventions.md), patch releases can change source compatibility.
- Check every exit from a consuming method. Transfer the receiver to another consuming method or consume its owned fields before writing `consume @` in the type’s defining module. An empty method can now fail. The statement ends ownership and emits no cleanup code. Keep actual resource disposal in place.
- Rebuild generated C together if different modules declare types with the same name. Carina now qualifies colliding generated names by module.
- To build the 0.2.4 sources directly, use the 0.2.4 binary archive with the matching standard library. The older compiler cannot parse the new receiver statement in the bundled library directly.

## Changed

- **Breaking:** A consuming method that leaves its receiver owned on an exit path can now fail the [ownership check](https://github.com/nv-lang/nova/blob/carina-v0.2.4/spec/decisions/02-types.md#L6539). Cleanup methods must still discharge owned fields.

## Fixed

- Interpolation preserves earlier values when a later conditional changes a binding. Large `u64` and `uint` values print without sign loss.
- Error handlers distinguish tuple components with different declared types even when their C layouts match. A user-defined `TimeoutError` no longer collides with the runtime type in a file without a module declaration.
- Selective imports bring in the defining module’s functions. Effect signatures can refer to a type declared in a later file of the same module.
- A local `on_timeout` runs before an enclosing `Fail` handler. Direct `with` handlers stay within their installation scope.
- Generic specialization follows local calls discovered inside specialized functions. Types with the same name in different modules get distinct generated C names.
- A supervised block cancelled before it starts skips its body and retains cleanup obligations.

## Added

- `novac emit` accepts multiple input files. Each output has `// novac:unit` and `// novac:unit-end` markers. The exit status reflects the most severe failure across inputs.
- Raw pointers support bulk memory operations and `offset_from`. Existing `dist` calls continue to work.
- Programs can call function-valued record fields, pass record variants as arguments and compile declarations with `#stable` metadata.
- Consuming methods can explicitly end receiver ownership with `consume @`.
- Typed errors support nested generic specializations and rethrowing with the original error type.
- Programs can use Unicode scalar escapes in character literals, read-only record variant fields and conditional expressions in interpolation slots.

## Known issues

- Calls to imported methods with inferred return types can fail type checking. Use an explicit return type where possible or build with [Oracle](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.18) for compatible sources.
- The [nova-compress 0.2.3 worker](https://github.com/nv-lang/nova-compress/tree/v0.2.3) was not retested in full after the record parser fix. Use its supported Oracle toolchain until compatibility is verified.

## Artifacts

The [release commit](https://github.com/nv-lang/nova/commit/60f15fba1c724fd7b00cb654f3ac9883ea3ebe00) («release: align standalone Carina 0.2.4 alpha pages with public main», 2026-12-19) supplies the Linux x86-64 tarball, Windows x86-64 ZIP and source tarball with pinned runtime dependencies.

The manual RC1 builds ran without Oracle. Linux used Clang. Windows used the [native build driver](https://github.com/nv-lang/nova/blob/carina-v0.2.4/scripts/tools/carina-native-build.py) with Clang and the MSVC x64 environment. Each binary archive contains `SOURCE-SHA` and `PROVENANCE.json` identifying the build inputs, executable and generated C. Repeated compilation reproduced the same C on each platform, including after unpacking the archives.

- Linux x86-64 generated C SHA-256 `5ff87d6507a2cdda865f90096a19a61a1f3f277598e2e9746606bafd980a408b`.
- Windows x86-64 generated C SHA-256 `f1010f599e750098f0569e20edd2063cc95e4fd4afaeec0f8eeb19de920dd287`. The bootstrap chain started with [Carina 0.2.3](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.3).

With one and four workers, six language fixtures passed on Linux and five on Windows. Three small [Canopus](https://github.com/nv-lang/canopus) programs also passed on Linux at both worker counts. These checks cover selected programs only.

Download all three archives and `SHA256SUMS` to one directory and run `sha256sum -c SHA256SUMS`.

Updated 2026-12-19 to document migration, changes since 0.2.3, limitations and build verification. The tag and files are unchanged.

[Full changelog](https://github.com/nv-lang/nova/compare/carina-v0.2.3...carina-v0.2.4)
