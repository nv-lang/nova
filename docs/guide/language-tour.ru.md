---
source_rev: 21dff1b37
source_date: 2026-08-02
---

[English](language-tour.md) | **Русский**

<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Экскурсия по языку Nova

Начните с функций и переменных, затем попробуйте типы, сопоставление
с образцом, методы и работу с ошибками. Дальше идут модули,
эффекты, владение и конкурентность.

Примеры взяты из [каталога `examples/tour`](../../examples/tour).
Чтобы запустить первый пример из клона репозитория, перейдите в
`examples` и соберите `tour/hello.nv`.
[Установка и первый запуск](quickstart.ru.md)

## 1. Hello, функции, переменные

`ro` объявляет read-only биндинг (никогда не переназначается); `mut`
объявляет переназначаемый. Типы выводятся почти во всех позициях —
пишите их явно только там, где это помогает читателю (сигнатура функции или
`mut`-биндинг, чьё начальное значение не делает тип очевидным).

```nova
module tour.hello

fn add(a int, b int) -> int => a + b

fn main() Io {
    ro name = "Nova"                 // inferred: str
    mut count int = 0                // explicit type, still inferred-friendly
    count += 1
    println("Hello, ${name}! count=${count}, add(2,3)=${add(2, 3)}")
}
```

```text
Hello, Nova! count=1, add(2,3)=5
```

Из каталога `examples` в Linux:

```bash
nova build tour/hello.nv -o hello
./hello
```

## 2. Типы: записи, типы-суммы, Option/Result, дженерики

`type X { ... }` объявляет **запись** (record) — heap-аллоцированный,
управляемый GC ссылочный тип. **Тип-сумма** требует маркер `enum`
(`type X enum A | B | C`, [D406](../../spec/decisions/02-types.md#d406-sum-type-синтаксис-через-enum-маркер-2026-07-01)) —
более старая «голая» форма с ведущим `|` выведена. `Option[T]`/`Result[T, E]` —
обычные типы-суммы из prelude. `[T]` на функции вводит параметр
дженерического типа.

```nova
module tour.types

type Point { x f64, y f64 }

type Shape enum
    | Circle(f64)
    | Rectangle(f64, f64)

fn area(s Shape) -> f64 => match s {
    Circle(r)       => 3.14 * r * r
    Rectangle(w, h) => w * h
}

fn first[T](xs []T) -> Option[T] {
    if xs.len() == 0 { None } else { Some(xs[0]) }
}

fn main() Io {
    ro p = Point { x: 1.0, y: 2.0 }
    println("p = (${p.x}, ${p.y})")

    ro c = Circle(2.0)
    ro r = Rectangle(3.0, 4.0)
    println("area(circle)=${area(c)} area(rect)=${area(r)}")

    ro xs = []int.of(10, 20, 30)
    ro empty = []int.new()   // `.of()` requires >=1 arg; empty is `.new()`
    println("first(xs)=${first(xs)} first(empty)=${first(empty)}")
}
```

```text
p = (1, 2)
area(circle)=12.56 area(rect)=12
first(xs)=Some(10) first(empty)=None
```

## 3. Сопоставление с образцом

`match` поддерживает литеральные паттерны, гварды (`n if n > 0`) и
деструктуризацию вариантов типа-суммы. `if <Pattern> = expr { } else { }` —
это if-let-форма Nova: она сопоставляет одновариантный паттерн и биндит
внутри `if`, падая в `else` при отсутствии совпадения (отдельного ключевого
слова `if let` нет).

```nova
module tour.patterns

type Shape enum
    | Circle(f64)
    | Square(f64)

fn describe(n int) -> str => match n {
    0          => "zero"
    n if n > 0 => "positive"
    _          => "negative"
}

fn area(s Shape) -> f64 => match s {
    Circle(r) => 3.14 * r * r
    Square(a) => a * a
}

fn main() Io {
    println("describe(0)=${describe(0)} describe(5)=${describe(5)} describe(-3)=${describe(-3)}")
    println("area(Circle(2.0))=${area(Circle(2.0))}")

    ro opts []Option[int] = [Some(1), None, Some(3)]
    mut total = 0
    mut missing = 0
    for o in opts {
        if Some(v) = o {
            total += v
        } else {
            missing += 1
        }
    }
    println("total=${total} missing=${missing}")
}
```

```text
describe(0)=zero describe(5)=positive describe(-3)=negative
area(Circle(2.0))=12.56
total=4 missing=1
```

## 4. Методы, протоколы, property-методы

Метод объявляется *вне* тела типа: `fn Type [mut] @name(...) -> R`.
Внутри тела `@field` читает поле приёмника. **Свойства по арности**
(D84/D409) позволяют одному имени быть и геттером, и сеттером: `@x() -> T`
читает, `mut @x(v T) -> @` пишет и флюэнтно возвращает приёмник (явный
`return self` не нужен — D409 делает это автоматически). `protocol` объявляет
структурный интерфейс; `#impl(...)` явно оптово подключает тип к протоколу
(D186).

```nova
module tour.methods

type Counter value { mut n int }

fn Counter mut @inc() -> () {
    @n += 1
}

fn Counter @value() -> int => @n
fn Counter mut @value(v int) -> @ {
    @n = v   // fluent setter, receiver returned automatically
}

type Sized protocol {
    @size() -> int
}

type Box { items []int }
fn Box @size() -> int => @items.len()

fn sum_sizes[T Sized](a T, b T) -> int => a.size() + b.size()

fn main() Io {
    mut c = Counter { n: 0 }
    c.inc()
    c.inc()
    println("counter after two inc = ${c.value()}")

    ro c2 = c.value(100)   // fluent setter, returns @ (Counter)
    println("after fluent set = ${c2.value()}")

    ro b1 = Box { items: []int.of(1, 2, 3) }
    ro b2 = Box { items: []int.of(4, 5) }
    println("sum_sizes = ${sum_sizes(b1, b2)}")
}
```

```text
counter after two inc = 2
after fluent set = 100
sum_sizes = 5
```

## 5. Строки и форматирование: `${}`, Display против Debug

`"${expr}"` интерполирует через протокол `Display` (`@display`) — просто,
для показа пользователю. `"${expr:?}"` маршрутизируется через `Debug`
(`@debug`) — диагностическая форма: `str` в Debug берётся в кавычки с
эскейпами, а в Display остаётся без кавычек; `int`/`bool` в обоих случаях
выглядят одинаково. `Option`/`Result` отлаживаются как
`Some(v)`/`None`/`Ok(v)`/`Err(e)`.

```nova
module tour.strings_tour

fn main() Io {
    ro name = "Nova"
    ro n = 42
    println("hello ${name}, n=${n}")

    ro s = "hi"
    println("display=${s} debug=${s:?}")

    ro some = Some(7)
    ro none = None as Option[int]
    println("debug(some)=${some:?} debug(none)=${none:?}")
}
```

```text
hello Nova, n=42
display=hi debug="hi"
debug(some)=Some(7) debug(none)=None
```

Тип также может оптово включить `#impl(Debug)`, чтобы получить производный
компилятором почленный рендер `TypeName { field: value }` (см.
[D229](../../spec/decisions/02-types.md) и
`spec_tests/conformance/d229_debug_format_spec.nv`) — там это проверяется
через `nova test` и `assert`.

## 6. Коллекции: Vec, HashMap, итераторы

`[]T` — **синтаксический алиас** для `Vec[T]` — методы работают прямо со
значением `[]T`, никакого boilerplate `.iter()` для вызова адаптеров не
нужно. Map-литерал `[k: v, ...]` напрямую конструирует `HashMap[K, V]`
(D108). У `Option`/`Result` есть настоящий монадический `flat_map` (bind,
без вложенности `Option[Option[U]]`) и `filter` (отбросить `Some` по
предикату).

```nova
module tour.collections_tour

import std.collections.hash_map.{HashMap}
import std.collections.vec_iter

fn main() Io {
    ro xs []int = []int.of(1, 2, 3, 4, 5, 6, 7, 8)
    println("count=${xs.iter().count()} evens=${xs.iter().filter(|x| x % 2 == 0).count()}")

    ro m HashMap[str, int] = ["a": 1, "b": 2, "c": 3]
    ro key = "b"
    ro val = m.get(key)
    println("m.len()=${m.len()} m[b]=${val}")

    ro port = Some(10).flat_map(|x| Some(x * 100)) ?? 8080
    ro none_port = (None as Option[int]).flat_map(|x| Some(x * 100)) ?? 8080
    println("port=${port} none_port=${none_port}")

    ro evens_only = Some(10).filter(|x| x % 2 == 0)
    ro odds_dropped = Some(3).filter(|x| x % 2 == 0)
    println("evens_only=${evens_only} odds_dropped=${odds_dropped}")
}
```

```text
count=8 evens=4
m.len()=3 m[b]=Some(2)
port=1000 none_port=8080
evens_only=Some(10) odds_dropped=None
```

## 7. Ошибки: Result + `?`, panic

Правило обработки ошибок в Nova ([docs/dev/idioms/error-handling.md](../dev/idioms/error-handling.md)):
**panic** — для нарушенного контракта вызывающего (баг программиста —
выход за границы, нарушенный `requires`) и никогда не восстановим;
**`Result[T, E]`** — для восстанавливаемого отказа с исследуемой причиной,
а `?` пробрасывает `Err` наружу из объемлющей функции, возвращающей `Result`
(D85). `Option[T]` зарезервирован для подлинного отсутствия (`find`, `get`),
а не для отказа — «опционального» близнеца у падающей операции нет.

```nova
module tour.errors

type ParseErr enum Empty | BadDigit

fn parse_digit(s str) -> Result[int, ParseErr] {
    if s == "" { return Err(Empty) }
    ro c = s.bytes()[0]
    if c < 48 || c > 57 { return Err(BadDigit) }
    Ok((c as int) - 48)
}

fn parse_two(a str, b str) -> Result[int, ParseErr] {
    ro x = parse_digit(a)?
    ro y = parse_digit(b)?
    Ok(x + y)
}

fn main() Io {
    match parse_two("3", "4") {
        Ok(sum)  => println("sum = ${sum}")
        Err(_e)  => println("parse failed")
    }
    match parse_two("3", "x") {
        Ok(sum) => println("sum = ${sum}")
        Err(_e) => println("parse failed as expected")
    }

    ro xs = []int.of(1, 2, 3)
    if xs.len() > 5 {
        ro _oob = xs[10]  // would panic: out-of-bounds is not reached here
    }
    println("done")
}
```

```text
sum = 7
parse failed as expected
done
```

## 8. Модули: папка = модуль, импорты, nova.toml

**Модуль** — это либо один файл `X.nv`, либо **папка** `X/`, чьи
равноправные файлы объявляют один и тот же путь `module` и разделяют одно
пространство имён — элементы одного равноправного файла видны в другом без
импорта. Каждый импорт-путь полностью квалифицирован от **package**-корня
(директории с `nova.toml`); собственные модули пакета импортируются так же,
как внешнего пакета — например, `std.collections.vec` тянется в пакет `std`
откуда угодно, в том числе из другого модуля внутри самого `std`.

```nova
module tour.greeter

export type Greeting { text str }

export fn greet(name str) -> Greeting => { text: "Hello, ${name}!" }
```

```nova
module tour.greeter

import std.unicode

export fn shout(g Greeting) -> str => g.text.to_upper()
```

```nova
module tour.modules_tour

import nova_examples.tour.greeter.{greet, shout}

fn main() Io {
    ro g = greet("Nova")
    println(g.text)
    println(shout(g))
}
```

```text
Hello, Nova!
HELLO, NOVA!
```

Минимальный `nova.toml` в корне пакета объявляет имя пакета и версию — см.
[быстрый старт](quickstart.ru.md#привет-nova) для самого маленького из возможных.
Workspace (`[workspace] members = [...]`) группируют несколько пакетов в
monorepo, как это делает корневой `nova.toml` этого репозитория для
`std/`, `examples/` и `spec_tests/`.

## 9. Эффекты в типах

Сеть, диск, часы, случайность, логирование, мутация, ошибки — в Nova всё это
**эффекты**. Функция объявляет в сигнатуре ровно те эффекты, которые *сама*
выполняет; вызов другой функции не подтягивает её эффекты в сигнатуру
вызывающего (единственное исключение — `Fail`, распространяющийся
транзитивно). У каждого эффекта есть **обработчик**, перехватывающий его
операции и подставляемый через `with Handler = effect X { ... } { body }` —
подмените на детерминированную заглушку для тестов, не трогая
тестируемую функцию. Это отличается от `protocol`: эффект — это «как что-то
сделать» (подменяемая реализация), протокол — «что значение умеет»
(фиксировано для типа). Внутренние модули (`std/**`) и программы
(`examples/**`) собираются под `--strict-effects` (`nova build
--strict-effects`) — экспериментальным флагом, который повышает
предупреждения о необъявленных транзитивных эффектах и стирании эффектов до
жёстких ошибок.

```nova
module tour.effects_tour

type Counter effect {
    fn next() -> int
}

fn count_three() Counter -> int {
    ro a = Counter.next()
    ro b = Counter.next()
    ro c = Counter.next()
    a + b + c
}

fn main() Io {
    mut state = 0
    with Counter = effect Counter {
        next() -> int {
            state += 1
            return state
        }
    } {
        ro total = count_three()
        println("total = ${total}")   // 1 + 2 + 3 = 6
    }
}
```

```text
total = 6
```

## 10. Владение: consume, defer, авто-`@cleanup`

Привязка `consume` владеет ресурсом. Если ресурс требует явного
потребления, передайте его дальше или закройте на каждом пути выхода.
Для привязки `consume r = expr` с одним именем компилятор вставляет
автоматическую очистку, если тип объявляет `@cleanup` без эффектов.
Очистка выполняется при выходе, если привязка всё ещё владеет ресурсом.

Блок `defer { … }` регистрирует действие при выходе из области.
Пример печатает сообщения в порядке, обратном регистрации.
[Правила владения и очистки](../../spec/runtime.ru.md)

```nova
module tour.consume_tour

type Resource consume { id int }

fn Resource consume @cleanup(_outcome ScopeOutcome) -> () {
    ()
}

fn Resource consume @close() -> () { () }

fn make(id int) -> Resource => { id }

fn main() Io {
    {
        defer { println("first defer registered, runs LAST") }
        defer { println("second defer registered, runs FIRST") }
        println("inside scope")
    }
    println("explicit-consume demo below")
}


test "D432: bare consume-let never touched still compiles + runs" {
    consume r = make(1)
    ro id_val = r.id
    assert(id_val == 1)
}


test "explicit consume + close still works (pre-D432 form)" {
    consume r2 = make(2)
    r2.close()
    assert(true)
}
```

Вывод `nova build` (только `main` — `test`-блоки запускаются под `nova test`):

```text
inside scope
second defer registered, runs FIRST
first defer registered, runs LAST
explicit-consume demo below
```

`nova test` на том же файле: `PASS: 1  FAIL: 0`.

## 11. Конкурентность: spawn, parallel for, supervised, каналы

Блок `spawn { … }` запускает дочерний файбер. Область
`supervised { … }` ждёт его завершения перед выходом. В примере
`deadline:` задаёт общий срок ожидания. `parallel for`
собирает значения в порядке завершения итераций. Канал передаёт
результат от дочернего файбера к коду, который его ждёт.
[Простые примеры конкурентности](structured-concurrency.ru.md)

```nova
module tour.concurrency

import std.time.duration

fn probe(latency_ms int, deadline Monotonic) Time -> str {
    ro { tx, rx } = Channel[bool].new(1)
    mut timed_out = AtomicBool.new(false)
    with Fail[TimeoutError] = |_e| { timed_out.store(true) } {
        supervised(deadline: deadline) {
            spawn {
                latency_ms.to_millis().sleep()
                ro _ = tx.try_send(true)
            }
        }
    }
    if timed_out.load() {
        "cancelled"
    } else {
        match rx.try_recv() {
            Some(_) => "done"
            None    => "cancelled"
        }
    }
}

fn fan_out(latencies []int, deadline Monotonic) Time -> []str {
    ro outcomes = parallel for i int in 0..latencies.len() {
        probe(latencies[i], deadline)
    }
    outcomes
}

fn main() Time Io {
    ro latencies []int = [10, 20, 300]   // ms; last one misses the budget
    ro t0 = Monotonic.now()
    ro deadline = t0 + 60.to_millis()
    ro outcomes = fan_out(latencies, deadline)
    mut done = 0
    mut cancelled = 0
    for i int in 0..outcomes.len() {
        if outcomes[i] == "done" { done += 1 } else { cancelled += 1 }
    }
    println("done=${done} cancelled=${cancelled}")
}
```

```text
done=2 cancelled=1
```

(В общем случае зависит от таймингов, но структурно: два источника
укладываются в бюджет 60 мс, 300-мс источник отменяется — а не молча
выбрасывается после завершения.)

## 12. FFI и unsafe, кратко

Тип opaque-указателя Nova — `*()` (указатель на unit — `void*` в C); старый
встроенный тип `ptr` удалён. Оборачивайте сырой `*()` в запись для
**типизированного хендла**, чтобы разные нативные ресурсы (файловый хендл
против сокетного) не были взаимозаменяемы на этапе компиляции, хотя на C-стороне
оба — `void*`. `extern "C" fn name(args) -> ret` (D282) объявляет привязку к
C-символу; полный cookbook — послойные обёртки, кортежные возвраты по
значению, линковка статической/разделяемой библиотеки через `[ffi]` в
`nova.toml` — в [docs/guide/ffi-cookbook.md](ffi-cookbook.md).

```nova
module tour.ffi_tour

type FileHandle { ro value *() }

fn main() Io {
    ro nothing *() = (0 as *())

    ro raw *() = 0x1000 as *()

    ro raw_as_int = raw as int
    ro raw_back *() = raw_as_int as *()
    println("raw == raw_back: ${raw == raw_back}")

    ro handle = FileHandle { value: raw }
    println("handle.value as int = ${handle.value as int}")
    println("nothing as int = ${nothing as int}")

}
```

```text
raw == raw_back: true
handle.value as int = 4096
nothing as int = 0
```

## Куда дальше

- [spec/overview.ru.md](../../spec/overview.ru.md) — центральная идея (эффекты),
  killer-юзкейс и поддерживающие дизайн-решения на одной странице.
- [spec/decisions/](../../spec/decisions/) — журнал решений с номерами D,
  авторитетный источник для каждого кусочка синтаксиса и семантики Nova;
  каждая конструкция в этой экскурсии прослеживается до решения там.
- [Быстрый старт](quickstart.ru.md) — установка и запуск первой программы.
- [examples/flagship/aggregator](../../examples/flagship/aggregator) —
  полноразмерная версия примера конкурентности: настоящий HTTP-сервер, веб-UI
  и та же проверяемая эффектами сигнатура под `--strict-effects`.
- [docs/dev/idioms/error-handling.md](../dev/idioms/error-handling.md),
  [docs/guide/channels.md](channels.md), [docs/guide/ffi-cookbook.md](ffi-cookbook.md),
  [docs/guide/cleanup-cookbook.md](cleanup-cookbook.md) — глубже про
  ошибки, каналы/`select`, FFI и consume/cleanup соответственно.
- [docs/dev/test-conventions.md](../dev/test-conventions.md) — как работают
  `nova test` и маркеры `EXPECT_*`.
