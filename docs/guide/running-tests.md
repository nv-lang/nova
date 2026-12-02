<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Running tests

**English** | [Русский](running-tests.ru.md)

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

No walkdir, no parallel overhead:

```sh
./compiler-codegen/target/debug/nova-codegen test-build nova_tests/basics/literals.nv \
    --toolchain clang --keep-artifacts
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
