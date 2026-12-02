<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Запуск тестов

[English](running-tests.md) | **Русский**

Соберите команду `nova` из корня репозитория. Укажите оба пути, чтобы
запустить тесты языка и стандартной библиотеки.

```sh
# build nova CLI (one-time, or after changes)
cd nova-cli && cargo build --release && cd ..

# Run the language and standard library tests.
nova-cli/target/release/nova test spec_tests std
```

## Частые флаги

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

## Отладка одиночного теста

Без walkdir, без параллельных накладных расходов:

```sh
./compiler-codegen/target/debug/nova-codegen test-build nova_tests/basics/literals.nv \
    --toolchain clang --keep-artifacts
```

## Настройка toolchain'а

- **Windows:** `winget install LLVM.LLVM` (Clang, рекомендуется) +
  Visual Studio Build Tools (MSVC SDK + линкер, нужны и для Clang тоже).
- **Linux:** `apt install clang` или `dnf install clang`; GCC обычно уже
  установлен.
- **macOS:** `xcode-select --install` (Apple Clang).

Автоопределение выбирает сначала Clang, затем MSVC (Windows) или GCC
(Linux). Переопределить: `--toolchain clang|msvc|gcc` или через
переменные окружения (`NOVA_CLANG`, `NOVA_GCC`, `NOVA_VCVARS`).
