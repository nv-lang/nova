<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Carina 0.2.2 (alpha)

Carina 0.2.2 is a Windows x86_64 alpha. It fixes compiler crashes
on anonymous records and adds support for simple C function declarations,
standalone blocks and inclusive ranges. The published compiler combines
selected changes with the 0.2.1 source base. The release tag also
contains features outside the Windows binary.

## Upgrading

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

## Removed

- **Breaking:** The archive no longer provides `setup-env.ps1`.
  Scripts that previously loaded it must set `NOVA_STD_PATH` explicitly
  when running outside the extracted directory.

## Changed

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

## Fixed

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

## Added

- Carina accepts [free C functions with scalar signatures](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/extern_decl/pos_1.nv)
  such as `extern "C" fn abs(v i32) -> i32` and emits calls using the
  declared C symbol. [`extern "nova"`](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/extern_decl/neg_1.nv)
  declarations remain unsupported.
- A [standalone block](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/bare_block/pos_1.nv) can introduce local
  bindings and update a variable from the enclosing scope.
- A [`for` loop over an inclusive range](https://github.com/nv-lang/nova/blob/9a78d29d6f2c301032f849ad472b9acb5b956ddf/novac/fixtures/for_inclusive/pos_1.nv)
  visits the upper bound. Summing `0..=4` yields 10.

## Known issues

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

## Artifacts

Download the [Windows ZIP](https://github.com/nv-lang/nova/releases/download/carina-v0.2.2/nova-carina-0.2.2-135combined-windows-x86_64.zip)
and [`SHA256SUMS`](https://github.com/nv-lang/nova/releases/download/carina-v0.2.2/SHA256SUMS) into one directory and run
`sha256sum -c SHA256SUMS`.

The ZIP contains `novac.exe`, `std/`, licenses, `PROVENANCE.json`
and `SOURCE-SHA`. The latter identifies the [0.2.1 base revision](https://github.com/nv-lang/nova/commit/3729abcce42ec2d94efc898ec6eafe91ff6210d5)
plus the selected backports. GitHub's automatic source archives follow
the release tag. There is no separate source archive for the combined build.

| File | SHA-256 |
|---|---|
| Windows ZIP | `c727288f301b4b8849bffe4d6e75b7bc9f55589472cfec97029d70521d16fb69` |
| `novac.exe` (4,442,624 bytes) | `63ef8c6cc0996264ae41a964abaa41fb3d4d6b2a82a788a1fec2f9344c981327` |

[Full changelog](https://github.com/nv-lang/nova/compare/carina-v0.2.1...carina-v0.2.2)
