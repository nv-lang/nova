<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Миграция на `Exclusive`: замыкания на границе файбера

[English](exclusive-closures.md) | **Русский**

При `NOVA_EXCLUSIVE=1` компилятор маркирует каждое замыкание, которое вместе
с кадром-владельцем удерживает алиас изменяемого состояния, и не пропускает
такое замыкание через границу файбера. Марка — `Exclusive`, маркерный эффект
([D493](../../spec/decisions/04-effects.md#d493-маркерные-эффекты-безопасности-в-строках)).
Автор её не пишет: компилятор выводит её сам, а отказ возникает там, где
замыкание передают дальше. Эта страница — для авторов, чей код собирался
прежде и отказывает теперь: что означает отказ и как лечить каждое место
одним из трёх способов.

На момент написания страницы проверка по умолчанию выключена и включается
переменной окружения `NOVA_EXCLUSIVE=1`; см. [Переключатель](#переключатель).
Норма — D493 с амендментом от 2026-12-08 и тремя дополнениями к нему того же
дня.

Про сами формы границы читайте
[структурную конкурентность](structured-concurrency.ru.md), про `consume` —
[типы с владением](consume-types.ru.md).

## Что происходит

Граница файбера — это `spawn`, `parallel for` или `detach`. Обработчик
каждого соединения сервера работает в своём файбере, поэтому замыкание,
захватившее изменяемое состояние сервера, может выполняться в тот же момент,
что и код, которому это состояние принадлежит. При планировании M:N два
`next_id += 1` — настоящая гонка за данные.

С включённым переключателем компилятор читает захваты каждого замыкания в
точке его создания. Если замыкание захватило по ссылке значение типа без
`#share` и после создания замыкания у значения больше одного держателя (кадр
продолжает им пользоваться или его держит второе замыкание), замыкание
получает марку `Exclusive`. В этой точке ничего не сообщается:

```nova
fn main() {
    mut next_id = 1
    ro next = || {
        next_id += 1
    }
    next()
}
```

Это компилируется и работает. `next` промаркирован, и вызвать его в том же
файбере законно: внутри одного файбера изменяемое состояние и замыкания над
ним работают как прежде.

Марка едет со значением: через локальные связи, возврат, поле, контейнер,
аргумент. Проверяется она только в двух местах:

* **контракт `forbid Exclusive`** — параметр, поле или элемент канала, чей
  fn-тип запрещает маркер, не принимает промаркированное значение;
* **граница файбера** — функциональное значение проходит её только из слота,
  чей тип явно запрещает маркер: `forbid Exclusive` в самом fn-типе либо
  bound `[E forbid Exclusive]` переменной строки. Слот без запрета ничего не
  доказывает, даже если в нём лежит чистое замыкание.

Вне этих двух мест ничего не меняется: синхронная высшая функция
(`map`, `measure`, вызов под замком) принимает промаркированное замыкание
как прежде.

## До и после: счётчик в HTTP-обработчике

Так устроен JSON API поверх списка в памяти: `next_id` и `items` — локали
строителя маршрутизатора, а обработчик, зарегистрированный на маршруте,
захватывает оба. Это сокращённая копия примера `03-json-api` из Polaris.

**До — отказ** (первое лекарство ниже):

```nova
type ServerRequest value { ro path str }

type Handler[E forbid Exclusive] fn(ServerRequest) E -> int

fn serve(handler Handler) Detach -> () {
    detach {
        ro _ = handler(ServerRequest { path: "/todos" })
    }
}

fn main() Detach -> () {
    mut next_id = 1
    mut items = Vec[int].new()
    serve(fn(_req ServerRequest) -> int {
        ro created = next_id
        next_id += 1
        items.push(created)
        created
    })
}
```

```text
error: [E_FIBER_UNSAFE_ARG] this closure passed to `serve`'s parameter `handler` (row `fn(..) E -> ..`) carries the marker effect `Exclusive`, which that row forbids (`forbid Exclusive`; D493 §3–§4; NOVA_EXCLUSIVE=1). Fix: keep the state out of the fiber — a `#share` type (`Mutex`, `AtomicInt`), `consume`, `spawn consume` — so no marker is inferred.
```

`Handler[E forbid Exclusive]` — тип-носитель библиотеки: обработчик, который
будет исполнен позже в другом файбере, попадает в него, только если свободен
от марки. Замыкание увеличивает `next_id` и кладёт в `items`, поэтому оно
промаркировано, и строка регистрации отказана. Код не стал неверным — гонка
была всегда, просто компилятор прежде пропускал её молча.

**После — принято:** счётчик и список переезжают в один тип с `#share` под
`Mutex`, а обработчик вызывает его метод:

```nova
import std.runtime.sync.{Mutex}

type ServerRequest value { ro path str }

#share
type TodoStore value priv {
    mut lock    Mutex
    mut items   Vec[int]
    mut next_id int
}

fn TodoStore.new() -> TodoStore => { lock: Mutex.new(), items: [], next_id: 1 }

fn TodoStore mut @create() -> int {
    consume g = @lock.lock()
    ro created = @next_id
    @next_id += 1
    @items.push(created)
    created
}

type Handler[E forbid Exclusive] fn(ServerRequest) E -> int

fn serve(handler Handler) Detach -> () {
    detach {
        ro _ = handler(ServerRequest { path: "/todos" })
    }
}

fn main() Detach -> () {
    mut store = TodoStore.new()
    serve(fn(_req ServerRequest) -> int => store.create())
}
```

Тип с `#share` говорит проверке, что алиас безопасен: замыкание, захватившее
`store`, марки не получает, и на строке регистрации автор ничего не пишет.
Замок берётся один раз на действие: `@create` читает счётчик, увеличивает его
и кладёт элемент под одним взятием, поэтому два обработчика не получат
одинаковый идентификатор.

## Три лекарства

Каждый отказ по `Exclusive` лечится одним из трёх одних и тех же
изменений. Какое подходит — зависит от того, кому состояние нужно после.

**1. Общее состояние — тип с `#share`.** Состояние остаётся общим для всех
файберов, а синхронизация живёт внутри типа: `Mutex` вокруг записи или
`AtomicInt`, если общим является только счётчик. Это пара «до и после» выше.
Своему типу `#share` дают только тогда, когда доступ к нему действительно
синхронизирован; компилятор сверяет поля с белым списком D446.

**2. Передача владения — `consume`.** Файбер, получивший состояние, остаётся
его единственным держателем; кадр, отдавший его, больше его не трогает:

```nova
fn main() {
    mut items = Vec[int].new()
    supervised {
        spawn consume items {
            items.push(1)
            println(items.len())
        }
    }
}
```

`spawn consume` и `detach consume` описаны в
[типах с владением](consume-types.ru.md) (D503). Если состояние вообще не
нужно разделять, самое простое лекарство — создать его внутри границы:
состояние, созданное внутри `spawn`, свободно, ничего не захвачено.

**3. Носитель запрещает марку.** Вы — автор функции или типа, получающего
значение, которое будет исполнено позже внутри границы. Объявите требование
один раз, в слоте: bound на переменной строки типа-носителя либо
`forbid Exclusive` в fn-типе параметра:

```nova
fn serve(handler fn() forbid Exclusive -> ()) Detach -> () {
    detach {
        handler()
    }
}

fn main() Detach -> () {
    serve(|| { println("hello") })
}
```

Тогда промаркированный аргумент отказывает там, где его передают, — на
строке регистрации у вызывающего, с именем вашего параметра в сообщении.

Требование объявляется один раз, в слоте, и само защищает границу. Функция,
которая только передаёт значение дальше — вызывает его последовательно, вне
границы файбера, — ничего не объявляет: марка — свойство значения, а не
строки функции, которая его случилось вызвать. Помощник между автором
замыкания и границей оставляет прежнюю строку — как и функция в Rust,
последовательно вызывающая замыкание `!Send`, не нуждается в bound'е `Send`.

**Где пишется запрет.** Пять форм, одно правило — запрет принадлежит
объявлению слота:

* конкретная строка — `forbid` открывает запреты, запятой перед ним нет:
  `fn() Net Time forbid Exclusive -> ServerResponse`;
* переменная строки — гарантию несёт bound: `Handler[E forbid Exclusive]`.
  Переменная с bound'ом `[E effects]` принимает эффекты фактического
  значения, но не его запреты, и против `Exclusive` ничего не доказывает —
  доказывает только `[E forbid Exclusive]`;
* не на месте использования — `Handler[Net Time]` называет эффекты
  аргумента; внутри аргумента типа на месте использования запрет не пишут,
  носитель объявляет его один раз;
* не в именованной функции — её строка говорит, что функция делает, и
  `fn g() Io forbid Db -> ()` — ошибка; запрет — контракт слота: тип
  параметра, поле, bound;
* голое имя носителя — если в кадре есть одноимённая переменная строки,
  `Handler` читается по параметру самого носителя, а `Handler[Io]` — по
  переменной кадра.

## Как читать отказы

Один код на причину. Каждый текст называет D493 и переключатель
`NOVA_EXCLUSIVE=1`.

**`E_FIBER_UNSAFE_ARG` — промаркированное значение вошло в контракт
`forbid Exclusive`.** Аргумент отказывает в точке вызова, на самом аргументе.
Это отказ из пары «до и после»: замыкание держит алиас, параметр запрещает
марку. Тот же код получает значение, чистота которого *не доказана*, — оно
прочитано из слота без запрета (`Undecided`), пусть даже чистого:

```nova
type ExclUnprovenSlot value {
    task fn() -> ()
}

fn run_later(task fn() forbid Exclusive -> ()) Detach -> () {
    detach {
        task()
    }
}

fn noop() -> () {}

fn main() Detach -> () {
    ro slot = ExclUnprovenSlot { task: noop }
    run_later(slot.task)
}
```

```text
error: [E_FIBER_UNSAFE_ARG] the value of field `task` passed to `run_later`'s parameter `task` (row `fn(..) forbid Exclusive -> ..`) is not proven free of `Exclusive` (`Undecided`): it is read from the field `task` of `ExclUnprovenSlot` (row `fn(..) -> ..`), whose row has no `forbid Exclusive` (D493 §2, amendment of 2026-12-08; NOVA_EXCLUSIVE=1). Fix: add `forbid Exclusive` to the row of that slot.
```

Лекарство — в слоте, а не в точке вызова: `forbid Exclusive` в fn-типе
поля.

**`E_FIBER_UNSAFE_CALL` — сама граница: слот ничего не доказывает.**
Значение вызывается или ставится обработчиком внутри тела границы, а пришло
оно из слота без запрета: поля, элемента канала или параметра, у которого нет
ни `forbid Exclusive`, ни переменной строки с bound'ом. Поле:

```nova
type ExclSlot value {
    task fn() -> ()
}

fn drain(bg ExclSlot) {
    ro task = bg.task
    supervised {
        spawn {
            task()
        }
    }
}

fn noop() -> () {}

fn main() {
    drain(ExclSlot { task: noop })
}
```

```text
error: [E_FIBER_UNSAFE_CALL] call to `task` inside a `spawn` body — the value is read from the field `task` of `ExclSlot` (row `fn(..) -> ..`), and that row has no `forbid Exclusive` (D493 §2, amendment of 2026-12-08; NOVA_EXCLUSIVE=1): for a marker effect a slot proves the marker absent only by an explicit prohibition, so the value is `Undecided` here — a plain fn slot may hold a closure whose row carries `Exclusive`. Fix: add `forbid Exclusive` to the row of that slot (or a bound forbidding it to its function); marked values are then refused where they are stored or passed.
```

Добавьте `forbid Exclusive` в fn-тип поля — и тот же `main` проходит:

```nova
type ExclSlot value {
    task fn() forbid Exclusive -> ()
}

fn drain(bg ExclSlot) {
    ro task = bg.task
    supervised {
        spawn {
            task()
        }
    }
}

fn noop() -> () {}

fn main() {
    drain(ExclSlot { task: noop })
}
```

С параметром встречается автор библиотеки. Аргумент здесь чистый; отказан
недоказанный параметр:

```nova
fn serve(handler fn() -> ()) Detach -> () {
    detach {
        handler()
    }
}

fn main() Detach -> () {
    serve(|| { println("hello") })
}
```

```text
error: [E_FIBER_UNSAFE_CALL] call to parameter `handler` inside a `detach` body — the parameter may carry `Exclusive`: its row does not forbid the marker, and it has no row variable with the bound `[E forbid Exclusive]` (D493 §4, D446; NOVA_EXCLUSIVE=1). Fix: declare the parameter as `fn() forbid Exclusive -> ()`, or give the function a row variable with that bound, so a marked argument is refused where it is passed.
```

Лекарство — третье: `forbid Exclusive` в типе параметра (принятый код выше)
либо `[E forbid Exclusive]` у функции. Параметр, который сам несёт марку,
отказывает с тем же кодом.

**Без отказа: помощник последовательно вызывает промаркированное значение.**
Именованная функция, которая только вызывает промаркированное значение —
последовательно, вне границы файбера, — отказа не получает, и её
собственная строка маркера не несёт. Диагностики
`E_UNDECLARED_MARKER_EFFECT` больше нет: марка — свойство значения, а не
строки каждой функции вверх по цепочке вызовов, «транзитивно» ничего не
объявляется. Это компилируется как есть:

```nova
fn run(f fn() -> ()) -> () {
    f()
}

fn main() {
    mut acc = 0
    run(|| { acc += 1 })
    acc += 1
}
```

Значение по-прежнему промаркировано и по-прежнему отказывает там, где это
важно: передайте его в `run_later` выше, в слот с `forbid Exclusive` или на
границу — и отказ будет `E_FIBER_UNSAFE_ARG` или `E_FIBER_UNSAFE_CALL`.
Гарантию даёт `forbid Exclusive` в слоте границы, а не строки функций на
пути к ней. Если значение должно пересечь границу, лекарство — в
состоянии, те же три: здесь `acc` становится `AtomicInt`, марка не
выводится, и нигде ничего не отказывает.


## Ложные марки

Анализ читает типы и держателей, а не поток управления. Он не знает,
пересекаются ли два файбера по времени на самом деле, поэтому замыкание над
алиасом, который по факту никогда не используется из двух файберов сразу,
маркируется так же:

```nova
fn main() {
    mut hits = 0
    ro bump = || { hits += 1 }
    bump()
    bump()
    supervised {
        spawn {
            bump()
        }
    }
}
```

Кадр дважды вызывает `bump` и после `spawn` уже не трогает `hits`, то есть
алиас по факту никогда не используется из двух файберов одновременно. Но
кадр трогает `hits` после создания замыкания — два держателя, — и замыкание
промаркировано:

```text
error: [E_FIBER_UNSAFE_CALL] call to `bump` inside a `spawn` body — the value's row carries the marker effect `Exclusive` (D493 §4, amendment of 2026-12-08; NOVA_EXCLUSIVE=1): it holds an alias that needs exclusive access, and under M:N scheduling this fiber may run concurrently with the frame that owns it. The author does not write the marker: it is inferred where a closure is created over such an alias (D4). Fix: keep the state out of the fiber — a `#share` type (`Mutex`, `AtomicInt`), `consume`, `spawn consume` — so no marker is inferred, or compute the result BEFORE `spawn` and capture it `ro`.
```

Это сделано намеренно (D493, дополнение от 2026-12-08, пункт 3): ложная марка
на законном коде допустима, лекарства — те же три. Здесь счётчика под
`AtomicInt` достаточно:

```nova
import std.runtime.sync.{AtomicInt}

fn main() {
    mut hits = AtomicInt.new(0)
    ro bump = || { ro _ = hits.fetch_add(1) }
    bump()
    bump()
    supervised {
        spawn {
            bump()
        }
    }
}
```

## Переключатель

`NOVA_EXCLUSIVE=1` включает проверку. Без переменной компилятор ведёт себя
ровно как прежде: каждый пример этой страницы, помеченный как *отказ*,
компилируется без переменной. На момент написания страницы умолчание —
выключено; включение умолчания — отдельная команда владельца, и страница
обновляется вместе с ней (план 279).

```sh
NOVA_EXCLUSIVE=1 nova check src/main.nv
```

## Что покрывает гарантия

Гонки за данные исключаются: написать программу, где два файбера трогают
одно несинхронизированное изменяемое значение, нельзя — либо тип
синхронизирован внутри (`#share`), либо владение уехало (`consume`), либо
компилятор отказал.

Логические гонки (два порядка событий, оба безопасны по памяти, один неверен
по смыслу) и взаимные блокировки не исключаются: здесь Nova наравне с Rust, и
статикой это не закрывается ни у кого.

Ограничение касается только пересечения границы. Внутри одного файбера
изменяемое состояние и замыкания над ним работают как прежде.
