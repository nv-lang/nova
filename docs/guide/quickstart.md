<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Quickstart

**English** | [Русский](quickstart.ru.md)

Install Oracle, then build and run your first Nova program.
`nova build` creates an executable using your system C compiler.

## Install (Windows x64)

1. Download [`nova-oracle-0.1.11-windows-x86_64.zip`](https://github.com/nv-lang/nova/releases/download/oracle-v0.1.11/nova-oracle-0.1.11-windows-x86_64.zip)
   from the [Oracle 0.1.11 release](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.11) and
   unzip it anywhere, e.g. `C:\nova`.
2. In a PowerShell session, from the folder you unzipped into, **dot-source**
   the setup script (the leading `. ` matters — without it the environment
   variables vanish when the script exits):

   ```powershell
   . .\setup-env.ps1
   ```

   This sets five environment variables (`NOVA_STD_PATH`, `NOVA_CG_INCLUDE`,
   `NOVA_RT_DIR`, `NOVA_GC_LIB_DIR`, `NOVA_GC_INCLUDE_DIR`) that tell
   `nova.exe` where to find the standard library and the C runtime when it
   isn't running from inside the Nova monorepo, and it adds the folder to
   `PATH` for the current session. To make this permanent, add the folder
   to your `PATH` and set the same five variables via
   *Settings → Environment Variables* (or `setx`).

3. Check it worked:

   ```powershell
   nova --version
   # nova 0.1.11
   ```

4. You also need a C compiler on your machine — Nova compiles to C, not
   directly to machine code. MSVC (Visual Studio Build Tools) is detected
   automatically via `vcvars64.bat`; Clang or GCC also work via
   `--toolchain`.

### Install (Linux x86-64)

1. Download and extract the [Oracle 0.1.11 Linux archive](https://github.com/nv-lang/nova/releases/download/oracle-v0.1.11/nova-oracle-0.1.11-linux-x86_64.tar.gz).
2. In Bash, open the extracted directory and run these commands.

   ```bash
   source ./setup-env.sh
   nova --version
   # nova 0.1.11
   ```

3. Install a C compiler to build programs. To build Oracle itself from
   source, follow the [Linux build guide](linux-build.md).

## Hello, Nova

Every Nova project needs its own `nova.toml` so the compiler knows the
package root. Create a folder with two files:

`nova.toml`:

```toml
[package]
name = "hello"
version = "0.1.0"
```

`hello.nv`:

```nova
module hello

fn main() {
    println("Hello, Nova!")
}
```

The module name (`hello`) has to match the package name for a `.nv` file
sitting directly at the project root — that's a Nova convention, not a
typo.

Build and run:

```powershell
nova build hello.nv
.\hello.exe
# Hello, Nova!
```

`nova build` compiles `hello.nv` all the way to `hello.exe` in one step
(Nova → C → native binary). There's also `nova check` (type-check only,
no C compiler needed) and `nova test` (runs in-file `test { ... }` blocks).

On Linux, run:

```bash
nova build hello.nv
./hello
# Hello, Nova!
```

Once the program prints `Hello, Nova!`, add [your first test](running-tests.md).

## After the first run

- [Run your first test](running-tests.md) in the `hello` project.
- [Create a package with two modules](authoring-a-module.md) and call
  an imported function.
- [Start a child fiber](structured-concurrency.md) and wait for it
  to finish.

## Experimental Carina compiler

[Carina 0.2.3](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.3) is available for
[Windows x86-64](https://github.com/nv-lang/nova/releases/download/carina-v0.2.3/nova-carina-0.2.3-windows-x86_64.zip)
and [Linux x86-64](https://github.com/nv-lang/nova/releases/download/carina-v0.2.3/nova-carina-0.2.3-linux-x86_64.tar.gz).
Use Oracle for the examples on this page.

## Where to go next

- [spec/overview.ru.md](../../spec/overview.ru.md) — main ideas, what's borrowed
  from where, tooling overview.
- [examples/flagship/aggregator](../../examples/flagship/aggregator) — the
  full-sized version of the example above: a real HTTP server (via the
  `http` package), a web UI with a waterfall visualization, and the same
  `Net Time Emit` effect signature checked by the compiler
  (`--strict-effects`). Comes with its own Dockerfile.
- [spec/decisions/](../../spec/decisions/) — the design decision log (D-numbers),
  the authoritative source for Nova syntax and semantics — every language
  feature traces back to a decision here.
- [docs/dev/test-conventions.md](../dev/test-conventions.md) — how `nova test` works,
  `EXPECT_*` markers, CLI flags.
- [docs/guide/linux-build.md](linux-build.md) — building from source on Linux/WSL2.
