<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Carina 0.2.0 (alpha)

Carina 0.2.0 is the first public alpha of the Nova compiler written in
Nova. It can compile its own source, check Nova files and emit C.
The published executable runs on Windows x86_64.

> **Verification warning.** Both archives match `SHA256SUMS`. The attached
> bootstrap report was replaced on 2026-10-13 and fails that check.
> It describes a separate build with a different executable hash.
> It cannot establish how the published `novac.exe` was built.

## Added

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

## Known issues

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

## Artifacts

| Download | Contents |
|---|---|
| [Windows x86_64 ZIP](https://github.com/nv-lang/nova/releases/download/carina-v0.2.0/nova-carina-0.2.0-windows-x86_64.zip) | `novac.exe`, `std/src`, `setup-env.ps1`, installation notes and licenses |
| [Source archive](https://github.com/nv-lang/nova/releases/download/carina-v0.2.0/nova-carina-0.2.0-src.tar.gz) | [Tagged sources](https://github.com/nv-lang/nova/commit/99756a8867f913bd6156ed10accf8a20edea00d1) including libuv |
| [Bootstrap report](https://github.com/nv-lang/nova/releases/download/carina-v0.2.0/proof-and-accept-receipt.txt) | Replacement report, with the checksum discrepancy described above |
| [SHA256SUMS](https://github.com/nv-lang/nova/releases/download/carina-v0.2.0/SHA256SUMS) | Checksums published on 2026-10-11 |

Download all four files to one directory and run `sha256sum -c SHA256SUMS`.
The ZIP and source archive should both report `OK`. The current report
returns `FAILED`, so the overall command exits with a nonzero status.

| File | Observed SHA-256 |
|---|---|
| `novac.exe` inside the ZIP | `b3df460726e92eca612d7df3497c1a6184c07f415bf58f80001717cb2cf8536f` |
| Replacement `proof-and-accept-receipt.txt` | `cb3466a2067914eadcee0fcf3487b18b6951e4740370909bb3f6099a0b34566d` |

Extract the ZIP and open PowerShell in its top-level directory.
Dot-source the setup script to set `NOVA_STD_PATH` for the current
session. Replace the example path with your local Nova source file.

```powershell
. .\setup-env.ps1
.\novac.exe check .\hello.nv
.\novac.exe emit .\hello.nv
```

The [hello example](https://github.com/nv-lang/nova/blob/99756a8867f913bd6156ed10accf8a20edea00d1/examples/basics/hello.nv) is in the source archive.

[Full changelog](https://github.com/nv-lang/nova/tree/carina-v0.2.0)
