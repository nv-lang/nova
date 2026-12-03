<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Running tests

**English** | [Русский](running-tests.ru.md)

## Your first test

In the `hello` project from the [quickstart](quickstart.md), create
`first_test.nv` beside `nova.toml` and `hello.nv`.

```nova
module hello

fn double(n int) -> int => n * 2

test "double returns twice its input" {
    assert(double(3) == 6)
}
```

From the project directory, run the test file:

```sh
nova test first_test.nv
```

The summary shows `PASS: 1  FAIL: 0`. The assertion checks that
`double(3)` returns `6`.

## Nova repository tests

Build the `nova` command from the repository root. Pass both paths to
run the language tests and standard library tests.

```sh
# build nova CLI (one-time, or after changes)
cd nova-cli && cargo build --release && cd ..

# Run the language and standard library tests.
nova-cli/target/release/nova test spec_tests std
```

## Common flags

```sh
nova test spec_tests --filter p546       # Select tests whose names contain p546.
nova test spec_tests std --mode release                 # -O3 -flto compilation
nova test spec_tests std --toolchain clang              # force toolchain
nova test spec_tests std --timeout 60                   # timeout per test
nova test spec_tests std --format json                  # JSON events (one per line)
nova test spec_tests std --format junit > results.xml   # JUnit XML for CI parsers
nova test spec_tests std --retries 2                    # retry transient AV/race fails
nova test spec_tests std --rerun-failed                 # only failed-last-time
```

## Single-test debugging

To rerun the first test with Clang, pass the test file explicitly:

```sh
nova test first_test.nv --toolchain clang
```

## Toolchain setup

- **Windows:** `winget install LLVM.LLVM` (Clang, recommended) +
  Visual Studio Build Tools (MSVC SDK + linker, required by Clang too).
- **Linux:** `apt install clang` or `dnf install clang`; GCC usually
  pre-installed.
- **macOS:** `xcode-select --install` (Apple Clang).

Auto-detection picks Clang first, then MSVC (Windows) or GCC (Linux).
Override with `--toolchain clang|msvc|gcc` or via env-vars
(`NOVA_CLANG`, `NOVA_GCC`, `NOVA_VCVARS`).
