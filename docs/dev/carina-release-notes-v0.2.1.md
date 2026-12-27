<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Carina 0.2.1 (alpha)

Carina 0.2.1 ships a new Windows x86_64 compiler for rebuilding
Carina from its own source. The published `novac.exe` can regenerate
the same C source used to build it without running Oracle. The
post-release check compared generated C only. Native executable
reproducibility remains unverified.

## Upgrading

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

## Changed

- The Windows ZIP now includes `PROVENANCE.json` and `std/nova.toml`
  alongside the executable, library sources and setup script.
  The [build receipt](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/bootstrap-alpha-receipt.json) records the inputs,
  generated C, native compilation and smoke test results.
- The [generated C template](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/novac/src/emit_c/shell.tpl.c#L9772-L9779)
  now points errors in pseudo-terminal launch arguments and environment
  handling to the corresponding [`pty.nv` lines](https://github.com/nv-lang/nova/blob/ba173c19a0e8a8550a971b0db613f1805be4cfba/std/src/os/pty.nv#L111-L115).
  This is the only change under `novac/src` since 0.2.0.

## Added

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

## Known issues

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

## Artifacts

Download [the Windows ZIP](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/nova-carina-0.2.1-windows-x86_64.zip),
[the source archive](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/nova-carina-0.2.1-src.tar.gz),
[`bootstrap-alpha-receipt.json`](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/bootstrap-alpha-receipt.json),
[`seed-descriptor.json`](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/seed-descriptor.json),
[`release-notes.md`](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/release-notes.md) and [`SHA256SUMS`](https://github.com/nv-lang/nova/releases/download/carina-v0.2.1/SHA256SUMS)
to one directory. Run `sha256sum -c SHA256SUMS` to verify all five files.

| File | Bytes | SHA-256 |
|---|---:|---|
| Published `novac.exe` (B1) | 3,663,360 | `824bf597f8f073c68961df8b824ef5d4e72c4b463c47b727a4e121716f6996f4` |
| C emitted by A and reproduced by B1 | 13,250,302 | `25c5404f1e8e175652f19c9ca6cb03d29de82cee70a7cd9f4258c6724115c8a0` |

To repeat the 2026-10-19 comparison, start Windows Command Prompt
in the root of the pinned source tree. Put the extracted compiler
directory on `PATH`. Use `cmd.exe` for raw output redirection so that
text conversion cannot change the bytes.

```bat
set "NOVA_STD_PATH=%CD%\std\src"
set "NOVAC_SELF_PATH=novac/src"
novac.exe emit novac/src/main.nv > B2raw.c
certutil -hashfile B2raw.c SHA256
```

Check that emission succeeds and the output matches the C row above.
The [post-release verifier](https://github.com/nv-lang/nova/blob/ee7fa2c71c93f5a7051b0d4b5b85c6127a12b7cf/scripts/tools/verify-carina-bootstrap-c.py)
and its [reference values](https://github.com/nv-lang/nova/blob/ee7fa2c71c93f5a7051b0d4b5b85c6127a12b7cf/scripts/guards/carina-bootstrap-c.baseline)
automate the comparison using a clean Git checkout. This step does
not build or test a second native executable.

[Full changelog](https://github.com/nv-lang/nova/compare/carina-v0.2.0...carina-v0.2.1)
