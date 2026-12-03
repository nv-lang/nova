<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Запуск тестов

[English](running-tests.md) | **Русский**

## Первый тест

В проекте `hello` из [быстрого старта](quickstart.ru.md) создайте
`first_test.nv` рядом с `nova.toml` и `hello.nv`.

```nova
module hello

fn double(n int) -> int => n * 2

test "double returns twice its input" {
    assert(double(3) == 6)
}
```

Из каталога проекта запустите файл с тестом:

```sh
nova test first_test.nv
```

В сводке появится `PASS: 1  FAIL: 0`. Утверждение проверяет,
что `double(3)` возвращает `6`.

## Тесты репозитория Nova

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

Чтобы повторить первый тест с явным выбором Clang, передайте путь
к файлу:

```sh
nova test first_test.nv --toolchain clang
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
