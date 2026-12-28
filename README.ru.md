<div align="center">
  <img src="img/nova-logo.png" alt="Nova" width="120" />

  <h1>Nova</h1>

  <p><strong>Язык программирования для эпохи ИИ</strong></p>

  <p>
    <a href="https://nv-lang.org">Сайт</a> |
    <a href="docs/guide/quickstart.ru.md">Быстрый старт</a> |
    <a href="spec/nova-spec.ru.md">Спецификация языка</a> |
    <a href="CONTRIBUTING.md">Участие в проекте</a>
  </p>

  <p><a href="README.md">English</a> | <strong>Русский</strong></p>

  <img src="img/og-image.png" alt="Nova — A language for the AI era" />
</div>

---

Nova — компилируемый язык со строгой типизацией. Компилятор переводит
программу в C, затем C-компилятор создаёт исполняемый файл.

Сигнатура функции показывает, какие эффекты она объявляет. Например,
`Db` означает доступ к базе данных, `Net` — сетевые операции, `Time` —
доступ к часам, а `Fail` — возможность завершиться ошибкой.

```nova
fn process_order(o Order) Db Net Time Fail -> Receipt
```

Компилятор проверяет использование эффектов. Обработчик определяет, как
выполнять операции эффекта. Через `with` одна и та же функция может
работать с базой данных в приложении и с данными в памяти в тесте.

Nova поддерживает структурированную конкурентность через `spawn`,
`parallel for` и `supervised`. По умолчанию память освобождает сборщик
мусора Boehm. Для ресурсов с явным временем освобождения используйте
`consume`, чтобы вызвать очистку при выходе из области действия.

Чтобы собрать первую программу, начните с [установки](#установка).

## Примеры кода

### 1. Эффект и обработчик в тесте

```nova
// Declare an effect — a contract of operations, no fields
type Db effect {
    query(q Sql) -> []Row
    exec(q Sql)  -> ()
}

// Business logic: Db effect in the signature, implementation unknown
fn transfer(from u64, to u64, amount money) Db Fail -> () {
    ro src = Db.query(sql`SELECT * FROM accounts WHERE id = ${from}`)
    if src[0].balance < amount { throw InsufficientFunds }
    Db.exec(sql`UPDATE accounts SET balance = balance - ${amount} WHERE id = ${from}`)
    Db.exec(sql`UPDATE accounts SET balance = balance + ${amount} WHERE id = ${to}`)
}

// Production: real handler
fn main() Io Fail -> () =>
    with Db = postgres("postgres://...") {
        transfer(1, 2, 100)
    }

// Test: same code, in-memory handler, no mocks at all
test "transfer moves money" {
    ro mem = in_memory_db([
        Account { id: 1, balance: 500 },
        Account { id: 2, balance: 0 },
    ])
    with Db = mem {
        transfer(1, 2, 100)
        assert(mem.get(1).balance == 400)
        assert(mem.get(2).balance == 100)
    }
}
```

Один и тот же `transfer` работает в проде и в тесте — потому что
реализация `Db` подставляется через `with`, а не зашита в код. Никакого
DI-фреймворка, никакой mock-библиотеки.

### 2. Параллелизм без `async`/`await`

```nova
fn check_all(urls []str) Net Fail -> []HealthStatus =>
    parallel for url in urls {
        ro resp = Http.get(url)!!
        HealthStatus { url, code: resp.status, latency: resp.elapsed }
    }
```

Тип возврата — `[]HealthStatus`, не `Future<[]HealthStatus>`. **Цвета
функции не существует** — `Http.get` не объявлена async/sync, она
объявляет эффект `Net Fail` в сигнатуре, и этого достаточно.

`parallel for` — structured concurrency: все запросы летят параллельно,
scope ждёт всех, при ошибке хвост отменяется и `throw` пробрасывается
в caller через эффект `Fail` — обычный механизм обработки ошибок,
такой же как в синхронном коде. Та же `Http.get` работает и в обычном
цикле, и в `parallel for` — без изменений сигнатуры.

Вот этот паттерн вживую — флагманская демка
([examples/flagship/aggregator](examples/flagship/aggregator)): fan-out на
6 источников под одним общим дедлайном; опоздавшие по-настоящему
**отменяются**, а не бросаются; сервер репортит
`fibers_spawned/closed: 12/12` — ноль утечек как проверяемый факт:

![Nova flagship aggregator — parallel fan-out with real cancellation](docs/assets/aggregator-demo.gif)

Запустить самому: `docker run --rm -p 8187:8187` (образ — см.
[README демки](examples/flagship/aggregator/README.md)), или
дистиллированная версия на 30 строк:
[examples/mini_aggregator.nv](examples/mini_aggregator.nv).

### 3. Воспроизводимые случайные числа в тесте

```nova
fn pick_winner(participants []str) Random -> str =>
    participants[Random.range(0, participants.len())]

test "winner is deterministic with seed" {
    ro people = ["alice", "bob", "carol", "dave"]
    with Random = seed(42) {
        assert(pick_winner(people) == "carol")
        assert(pick_winner(people) == "alice")
    }
}
```

`Random` — обычный эффект. В проде — настоящий генератор; в тесте —
фиксированный seed, и результат **воспроизводим**. Никаких
`MockRandom`, никаких patch'ей. Тот же `pick_winner` работает в обоих
случаях.

### 4. Контракты и проверка условий

```nova
fn withdraw(mut acc Account, amount money) Fail -> ()
    requires amount > 0
    requires acc.balance >= amount
    ensures  acc.balance == old(acc.balance) - amount
=>
    acc.balance -= amount
```

Контракты **опциональны**. Без них код работает как в Go. С ними
компилятор пытается доказать инварианты статически (как F\* / Dafny);
что не может доказать — превращает в runtime-проверку в debug-режиме
и убирает в release.

Один и тот же язык покрывает спектр от скрипта до критичного к
корректности кода — пишешь столько контрактов, сколько нужно.

## Что следует из одной идеи

| Возможность | Как получается из effect+handler |
|---|---|
| Тесты без моков | Подмена handler'а через `with` |
| Транзакции | Handler `Db` буферизует операции, коммитит в конце scope'а |
| Capability security | `forbid Net, Fs { ... }` запрещает эффект — compile error |
| Time-travel debugging | Запись handler-вызовов → replay |
| Erlang-style supervision | `supervised { spawn ... }` + restart-стратегия handler'а |
| LLM-безопасный код | Побочные действия видны в сигнатуре функции |

## Управление памятью и блок realtime

**Программист пишет, GC работает.** Никаких префиксов памяти в обычном
коде. Циклы освобождаются автоматически. По умолчанию используется Boehm GC — консервативный,
паузы на практике до 16ms. Concurrent incremental GC — в roadmap v1.0
(Plan 25).

Для real-time зон (звук, торговля, embedded) — блок `realtime { ... }`.
Внутри него компилятор гарантирует отсутствие приостановок и GC-пауз;
нарушение — compile-time error:

```nova
fn map_audio(samples []f32, gain f32) -> []f32 =>
    realtime {
        samples.map(|x| x * gain)      // no GC, no suspension
    }
```

Для perf-критичного кода компилятор использует **escape analysis** —
не утекающие значения остаются на стеке без аллокаций. Программист не
пишет ничего особого.

## Языковые решения

- **Заголовочные файлы, `package`/`module` дуализм** — одно понятие
  модуля: модуль — это файл **или** папка peer-файлов с общим
  namespace (Go-style), объявляется `module parent.name`
  ([spec/decisions/07-modules.md](spec/decisions/07-modules.md), D29).
- **`null`** — только `Option[T]`.
- **Невидимые исключения** — только эффект `Fail[E]`, видимый в сигнатуре.
- **Никаких `async`/`await` keyword'ов** — suspension это ambient runtime, эффекты в типах: `Net`, `Io`, `Db`.
- **Перегрузка операторов на произвольные типы** — только стандартные через `@plus`, `@times`, ...
- **Макросы** — их нет вовсе; compile-time вычисления — `const` / `const fn`
  (типизированы и проверяются как обычный код — D199).
- **Глобальное mutable state** — `mut` поля/параметры локально, или специализированные state-эффекты с именем (`Counter`, `Cache`).
- **DI через рефлексию** — зависимости в эффектах или параметрах.
- **Mock-библиотеки** — handler'ы из языка.

## Содержание

- [Спецификация языка](spec/nova-spec.ru.md) — сводные главы на русском и английском
- [spec/README.ru.md](spec/README.ru.md) — редакции спецификации и как её читать
- [spec/overview.ru.md](spec/overview.ru.md) — главные идеи, что заимствует у кого, tooling
- [spec/revolutionary.ru.md](spec/revolutionary.ru.md) — **флагманские возможности**: effects + handlers, AI-first дизайн, контракты
- [spec/syntax.ru.md](spec/syntax.ru.md), [spec/effects.ru.md](spec/effects.ru.md), [spec/concurrency.ru.md](spec/concurrency.ru.md), [spec/modules.ru.md](spec/modules.ru.md), [spec/runtime.ru.md](spec/runtime.ru.md), [spec/conversions.ru.md](spec/conversions.ru.md) — главы
- [spec/decisions/](spec/decisions/) — журнал дизайн-решений с эволюцией
- [docs/guide/typed-pointers.md](docs/guide/typed-pointers.md) — каноничный синтаксис семейства `*T` (правило право-связывания V2/V3, ключевое слово `safe`, правила композиции модификаторов)
- [compiler-codegen/](compiler-codegen/) — Oracle, эталонный компилятор (Rust): парсер, type-checker, C-backend codegen, нативный runtime
- [novac/](novac/) — Carina, самокомпилируемый компилятор на Nova

## Экосистема

Компиляторы, стандартная библиотека и спецификация живут в этом
репозитории. Библиотеки и инструменты, которые можно поставлять независимо,
живут в отдельных репозиториях; пакеты Nova разрешаются и фиксируются через
`nova.lock.toml`. Некоторые пакеты включают нативные компоненты на C вместе
с кодом на Nova.

### Компиляторы

| Компилятор | Что это | Версия |
|---|---|---|
| Oracle | Эталонный компилятор (Rust) и команда `nova`. Для повседневной работы: `nova check`, `nova build`, `nova test`. | Кандидат 0.1.20 |
| [Carina](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.4) | Самокомпилируемый компилятор на Nova, в [`novac/`](novac/). Альфа: поддержка языка и пакетов пока ограничена. | [0.2.4 alpha](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.4) |

### Пакеты

В таблице указаны выпуски пакетов. Перед переходом на кандидат Oracle
проверьте совместимость версий зависимостей в файле блокировки.
См. [порядок перехода](docs/dev/oracle-release-notes-v0.1.20.md#upgrading).

| Пакет | Что это | Выпущено |
|---|---|---|
| [nova-polaris](https://github.com/nv-lang/nova-polaris) | Polaris ⭐ — веб-фреймворк: маршрутизатор, экстракторы, middleware, аутентификация, websocket'ы | [v0.3.2](https://github.com/nv-lang/nova-polaris/tree/v0.3.2) |
| [nova-http](https://github.com/nv-lang/nova-http) | HTTP/1.1-клиент и протокольное ядро; серверный фреймворк — в Polaris | [v0.4.1](https://github.com/nv-lang/nova-http/tree/v0.4.1) |
| [nova-tls](https://github.com/nv-lang/nova-tls) | TLS-клиент/сервер на базе mbedTLS | [v0.4.0](https://github.com/nv-lang/nova-tls/tree/v0.4.0) |
| [nova-compress](https://github.com/nv-lang/nova-compress) | Кодеки `deflate` / `gzip` / `zlib` / Brotli | [v0.3.0](https://github.com/nv-lang/nova-compress/tree/v0.3.0) |
| [nova-socks](https://github.com/nv-lang/nova-socks) | Клиент SOCKS5 (RFC 1928/1929): CONNECT, аутентификация по имени и паролю, адреса IPv4 и домены | [v0.1.3](https://github.com/nv-lang/nova-socks/tree/v0.1.3) |
| [nova-bignum](https://github.com/nv-lang/nova-bignum) | Числа произвольной точности на чистом Nova, без C-зависимостей | [v0.1.0](https://github.com/nv-lang/nova-bignum/tree/v0.1.0) |
| [nova-duckdb](https://github.com/nv-lang/nova-duckdb) | Привязка DuckDB для Nova с нативными библиотеками | [v0.2.2](https://github.com/nv-lang/nova-duckdb/tree/v0.2.2) |
| [nova-postgres](https://github.com/nv-lang/nova-postgres) | Ядро протокола PostgreSQL и plaintext-адаптер на `std.net`; работа продолжается, TLS подключает потребитель | [v0.1.1](https://github.com/nv-lang/nova-postgres/tree/v0.1.1) |
| [nova-alula](https://github.com/nv-lang/nova-alula) | Alula — ядро языка конечных автоматов, написанное на Nova | [v0.36.0](https://github.com/nv-lang/nova-alula/tree/v0.36.0) |

### Инструменты и инфраструктура

| Проект | Что это | Выпущено |
|---|---|---|
| [nova-lsp](nova-lsp/) | Языковой сервер с расширением для VS Code. Готовый сервер входит только в архив Oracle для Windows. | вместе с Oracle |
| [tree-sitter-nova](https://github.com/nv-lang/tree-sitter-nova) | Грамматика tree-sitter для Nova | [v0.1.0](https://github.com/nv-lang/tree-sitter-nova/tree/v0.1.0) |
| [editors/](editors/) | Плагины подсветки синтаксиса для нескольких редакторов | вместе с репозиторием |
| [nova-ui](https://github.com/nv-lang/nova-ui) | NovaUI — компоненты и инструменты для интерактивных интерфейсов на Nova | в разработке, тегов нет |
| [www](https://github.com/nv-lang/www) | Исходники сайта [nv-lang.org](https://nv-lang.org) | — |

### Сделано на Nova

| Проект | Что это |
|---|---|
| [Canopus](https://github.com/nv-lang/canopus) | Координация ACP-агентов: локальные и удалённые демоны, веб-интерфейс, CLI. Написан на Nova и Alula. |
| Carina | Самокомпилируемый компилятор в этом репозитории. |

## Статус

Кандидат Oracle рассчитан на Windows и Linux на x86-64 и macOS на Apple Silicon (ARM64) и Intel (x86-64).
Предварительные сборки Carina доступны для Windows и Linux. Синтаксис и API могут меняться между версиями.

| Компилятор | Для чего использовать | Версия и загрузка |
|---|---|---|
| Oracle | Основной инструмент Nova: `nova check`, `nova build`, `nova test`. | [Oracle 0.1.20](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.20), [заметки](docs/dev/oracle-release-notes-v0.1.20.md) |
| Carina | Самокомпилируемый компилятор в [`novac/`](novac/). Поддержка языка и пакетов пока ограничена. | [Carina 0.2.4 alpha](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.4), [заметки](docs/dev/carina-release-notes-v0.2.4.md) |

Oracle реализован на Rust. Парсер, проверка типов, генерация C и среда
выполнения находятся в [`compiler-codegen/`](compiler-codegen/). Команда
`nova` находится в [`nova-cli/`](nova-cli/).

### Возможности языка и среды выполнения

- Импорт из других модулей. Формы `import X.Y.Z`, `import X.{A, B}`
  и `export import X`. Компилятор автоматически импортирует прелюдию
  и обнаруживает циклы в импортах.
- Модуль может быть файлом `X.nv` или каталогом `X/` (D29 rev-3).
  Файлы каталога объявляют один модуль `module parent.X` и используют
  общее пространство имён. `export` открывает имена другим модулям.
  Файлы `*_test.nv` изолируют тесты, а каталог `internal/` ограничивает
  доступ к реализации. Атрибут `#forbid Net, Fs` запрещает эффекты в файле.
- Эффекты и обработчики (D61/D87). Ключевые слова `effect` и `handler`,
  выражение `with X = h { body }`, операция `interrupt v` и тип
  `Effect[E, IRT]`. Блоки `forbid` и `realtime` ограничивают операции.
- Структурированная конкурентность (D71/D75/D92). Формы `spawn`,
  `supervised`, `supervised(cancel: tok)` и `parallel for`, каналы и `select`.
- Планировщик M:N распределяет файберы между потоками. Каждый рабочий поток
  использует цикл событий libuv. Планировщик поддерживает вытеснение (D103).
- Контракты (D24). Условия `requires` и `ensures`, инварианты, ограничения
  чтения и записи, утверждения и проверка убывания. Для более сложных
  доказательств включите Z3.
- `defer` выполняет код при выходе из области действия, включая выход по
  `throw` или `panic` (D90). При выходе из блока `consume` вызывает
  `Consumable.on_exit(outcome)` с результатом `Success`, `Failure` или
  `Panic` (D188).
- Сборщик мусора Boehm предоставляет `heap_size`, `live_count` и `collect`.

## Установка

Ссылка на загрузку Oracle 0.1.20 ведёт на страницу планируемого выпуска.
До появления архивов используйте предыдущий выпуск или сборку из исходников.

1. Когда архивы станут доступны, скачайте и распакуйте архив для Windows
   x86-64, Linux x86-64 или macOS (ARM64 или x86-64).
   [Файлы выпуска](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.20)
2. Откройте каталог распакованного архива. В Windows выполните
   `. .\setup-env.ps1` в PowerShell. В Linux и macOS выполните
   `source ./setup-env.sh` в Bash.
3. Выполните `nova --version`. Команда должна вывести `nova 0.1.20`.
4. Для сборки программ установите C-компилятор. Подготовьте первую
   программу по [руководству быстрого старта](docs/guide/quickstart.ru.md).

## Сборка из исходников

```sh
git clone --recursive https://github.com/nv-lang/nova.git && cd nova
cd nova-cli && cargo build --release && cd ..
# → nova-cli/target/release/nova
```

Ручной pipeline, зависимости, платформенные заметки:
[docs/guide/building-from-source.ru.md](docs/guide/building-from-source.ru.md).

## Первые шаги

Когда `nova` собрана, запустите демонстрационную программу — один
самодостаточный файл, который компилируется, запускается и тестируется без
дополнительной настройки:

```sh
# build it to a native binary, then run it (prints the cart totals)
nova-cli/target/release/nova build examples/getting_started.nv -o getting_started
./getting_started

# run its in-file tests (handler-swapped, no mocks)
nova-cli/target/release/nova test examples/getting_started.nv
```

[`examples/getting_started.nv`](examples/getting_started.nv) проходит по
ключевой части стандартной библиотеки 0.1 примерно в 150 строках с
комментариями:

- `fn main` + `println` — базовый hello;
- тип **record** с доступом по именованным полям;
- **sum-тип** + исчерпывающий `match`;
- цикл `for`, накапливающий результат по диапазону;
- **алгебраический эффект**, подставляемый через `with`-блок handler'ом в
  `main`, а затем **подменяемый на другой in-memory handler** внутри
  `test {}` — та же бизнес-логика проверяется без единого мока.

Последний пункт — главный тезис Nova: handler'ы — это тестовый шов, так что
тестам не нужен mocking-фреймворк.

## Запуск тестов

Из корня репозитория запустите `nova test spec_tests std`, чтобы
проверить корпус языка и стандартную библиотеку. Чтобы запустить один
набор, укажите его путь. Чтобы выбрать тесты по имени, добавьте
`--filter <подстрока>`.

Команды, параметры и известные отказы описаны в
[руководстве по запуску тестов](docs/guide/running-tests.ru.md) и
[руководстве по сборке на Linux](docs/guide/linux-build.ru.md).

## Документация (`nova doc`)

Генерация документации из `///` и `//!` doc-comment'ов, с doc-tests,
intra-doc-links, stability/deprecation, JSON Schema 2020-12 output:

```sh
nova doc src/api.nv                # Markdown to stdout
nova doc src/api.nv --format json  # JSON (D107 schema v1)
nova doc src/api.nv --test         # run doc-tests
nova doc src/api.nv --check        # validate (broken links, missing summaries)
```

Полный user guide: [nova doc](docs/guide/nova-cli.md#nova-doc).

## SMT-верификация + настройка Z3

Nova включает статический верификатор контрактов (`requires`/`ensures`/`invariant`).
Без дополнительной настройки используется **TrivialBackend** (reflexive
tautologies, constant folding — без внешних зависимостей); для
полноценной верификации нужен **Z3**. Настройка, build-feature
`z3-backend` и шаги `vcpkg`: [docs/guide/z3-setup.ru.md](docs/guide/z3-setup.ru.md).

## Поддержка редакторов

Плагины подсветки синтаксиса для нескольких редакторов лежат в
[editors/](editors/) — полный список, команды установки для каждого
редактора и roadmap (LSP, tree-sitter, JetBrains) см. в
[editors/README.md](editors/README.md).

## Зеркала

**GitHub — источник истины.** Issues и pull request'ы принимаются только
там. Два других хостинга — зеркала, синхронизируемые пушем во все три
сразу — изменение, сделанное прямо в зеркале, будет перезаписано следующим
пушем, так что не присылайте туда патчи.

| Хостинг | Организация | Роль |
|---|---|---|
| GitHub | [github.com/nv-lang](https://github.com/nv-lang) | **источник истины** — issues, pull request'ы, релизы |
| GitVerse | [gitverse.ru/nv-lang](https://gitverse.ru/nv-lang) | зеркало |
| SourceCraft | [sourcecraft.dev/nv-lang](https://sourcecraft.dev/nv-lang/repos) | зеркало |

Таблица зеркал выше описывает репозиторий Nova; ссылки в разделе
[Экосистема](#экосистема) ведут на GitHub-источники отдельных пакетов.

## Безопасность

Сообщайте об уязвимостях приватно по правилам [политики безопасности](SECURITY.md).

## Лицензия

Nova распространяется на условиях одной из двух лицензий по выбору
пользователя:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

`SPDX-License-Identifier: MIT OR Apache-2.0`

Документация и спецификация языка распространяются под
[CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/).

### Вклад в проект

Любой вклад, намеренно отправленный для включения в проект, по умолчанию
лицензируется как `MIT OR Apache-2.0`, без каких-либо дополнительных
условий — в соответствии с разделом 5 Apache License 2.0.

Подробности — в [CONTRIBUTING.md](CONTRIBUTING.md). Коротко: коммиты должны
быть подписаны DCO (`git commit -s`), это проверяется CI.
