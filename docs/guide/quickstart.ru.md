---
source_rev: 07df7d2c9
source_date: 2026-08-02
---

<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Быстрый старт

[English](quickstart.md) | **Русский**

Установите Oracle, соберите первую программу Nova и запустите её.
`nova build` создаёт исполняемый файл через системный C-компилятор.

## Установка (Windows x64)

1. Скачайте [`nova-oracle-0.1.11-windows-x86_64.zip`](https://github.com/nv-lang/nova/releases/download/oracle-v0.1.11/nova-oracle-0.1.11-windows-x86_64.zip)
   из [релиза Oracle 0.1.11](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.11) и
   распакуйте куда угодно, например в `C:\nova`.
2. В сессии PowerShell, из папки, куда вы распаковали архив, выполните
   **dot-source** скрипта настройки (ведущее `. ` важно — без него переменные
   окружения исчезнут при выходе скрипта):

   ```powershell
   . .\setup-env.ps1
   ```

   Скрипт устанавливает пять переменных окружения (`NOVA_STD_PATH`,
   `NOVA_CG_INCLUDE`, `NOVA_RT_DIR`, `NOVA_GC_LIB_DIR`, `NOVA_GC_INCLUDE_DIR`),
   которые говорят `nova.exe`, где искать стандартную библиотеку и C-рантайм,
   когда он запускается не изнутри монорепозитория Nova, а также добавляет
   папку в `PATH` для текущей сессии. Чтобы закрепить это навсегда, добавьте
   папку в ваш `PATH` и задайте те же пять переменных через
   *Параметры → Переменные среды* (или `setx`).

3. Проверьте, что всё сработало:

   ```powershell
   nova --version
   # nova 0.1.11
   ```

4. Вам также понадобится C-компилятор на машине — Nova компилирует в C, а не
   напрямую в машинный код. MSVC (Visual Studio Build Tools) определяется
   автоматически через `vcvars64.bat`; Clang или GCC тоже работают через
   `--toolchain`.

### Установка (Linux x86-64)

1. Скачайте и распакуйте [архив Oracle 0.1.11 для Linux](https://github.com/nv-lang/nova/releases/download/oracle-v0.1.11/nova-oracle-0.1.11-linux-x86_64.tar.gz).
2. В Bash перейдите в каталог распакованного архива и выполните команды.

   ```bash
   source ./setup-env.sh
   nova --version
   # nova 0.1.11
   ```

3. Установите C-компилятор, чтобы собирать программы. Если вы собираете
   сам Oracle из исходников, следуйте [руководству для Linux](linux-build.ru.md).

## Привет, Nova

Каждому проекту Nova нужен свой `nova.toml`, чтобы компилятор знал корень
пакета. Создайте папку с двумя файлами:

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

Имя модуля (`hello`) должно совпадать с именем пакета для `.nv`-файла, лежащего
прямо в корне проекта — это конвенция Nova, а не опечатка.

Соберите и запустите:

```powershell
nova build hello.nv
.\hello.exe
# Hello, Nova!
```

`nova build` компилирует `hello.nv` до `hello.exe` за один шаг (Nova → C →
нативный бинарник). Есть также `nova check` (только type-check, без
C-компилятора) и `nova test` (запускает файловые блоки `test { ... }`).

В Linux выполните:

```bash
nova build hello.nv
./hello
# Hello, Nova!
```

Когда программа напечатает `Hello, Nova!`, добавьте [первый тест](running-tests.ru.md).

## Куда перейти после первого запуска

- [Запустите первый тест](running-tests.ru.md) в проекте `hello`.
- [Создайте пакет из двух модулей](authoring-a-module.ru.md) и вызовите
  функцию через импорт.
- [Запустите дочерний файбер](structured-concurrency.ru.md) и дождитесь
  его завершения.

## Экспериментальный компилятор Carina

[Carina 0.2.3](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.3) доступна для
[Windows x86-64](https://github.com/nv-lang/nova/releases/download/carina-v0.2.3/nova-carina-0.2.3-windows-x86_64.zip)
и [Linux x86-64](https://github.com/nv-lang/nova/releases/download/carina-v0.2.3/nova-carina-0.2.3-linux-x86_64.tar.gz).
Для примеров на этой странице используйте Oracle.

## Куда дальше

- [spec/overview.ru.md](../../spec/overview.ru.md) — основные идеи, что у кого
  заимствовано, обзор тулинга.
- [examples/flagship/aggregator](../../examples/flagship/aggregator) —
  полноразмерный пример: настоящий HTTP-сервер (через пакет
  `http`), веб-UI с визуализацией waterfall и та же сигнатура эффектов
  `Net Time Emit`, проверяемая компилятором (`--strict-effects`). Поставляется
  со своим Dockerfile.
- [spec/decisions/](../../spec/decisions/) — журнал проектных решений
  (D-номера), авторитетный источник по синтаксису и семантике Nova — каждая
  языковая возможность восходит к решению здесь.
- [docs/dev/test-conventions.md](../dev/test-conventions.md) — как работает
  `nova test`, маркеры `EXPECT_*`, флаги CLI.
- [docs/guide/linux-build.md](linux-build.md) — сборка из исходников на
  Linux/WSL2.
