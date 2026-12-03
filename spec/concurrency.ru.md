# Конкурентность

> Русская и английская редакции имеют равную силу.

## Структурные области и токены

Запускайте дочерний файбер в области `supervised` с помощью `spawn`.
Перед выходом область дожидается зарегистрированных дочерних файберов.
У точки входа `main` есть неявная область. [D92](decisions/06-concurrency.md#current-d92)

В этом примере `spawn { … }` запускает дочерний файбер, а
`supervised { … }` ждёт его завершения. Программа сначала печатает
`child`, затем `scope exited`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_spawn_scope_example.nv -->

```nova
module standalone.spec_spawn_scope_example

fn main() Io -> () {
    supervised {
        spawn {
            println("child")
        }
    }

    println("scope exited")
}
```

### Каналы и `select`

`Channel[T].new(capacity)` возвращает пару
`(ChanWriter[T], ChanReader[T])`. Ёмкость должна быть положительной.
`send` передаёт владение значением и ждёт места в полном буфере.
Если канал закрыт, `send` возвращает `false`. `recv()` возвращает
`Some(value)` для полученного значения и `None`, когда закрытый буфер
опустел. [D79](decisions/06-concurrency.md#current-d79) → [D91](decisions/06-concurrency.md#current-d91)

В `select` ветка `Some(value) = rx` готова при наличии значения.
Ветка `None = rx` готова, когда канал закрыт и пуст. Ветка
`_ = rx` принимает оба результата. Если ни одна операция не готова и указана ветка `_ => { … }`,
`select` сразу выполняет эту ветку.
[D79](decisions/06-concurrency.md#current-d79) → [D94](decisions/06-concurrency.md#current-d94) → [D414](decisions/06-concurrency.md#current-d414)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_channel_example.nv -->

```nova
module standalone.spec_channel_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    println(tx.send(7))
    tx.close()

    select {
        Some(value) = rx => { println(value) }
        None = rx => { println("closed too early") }
    }

    select {
        Some(_) = rx => { println("unexpected value") }
        None = rx => { println("closed") }
    }
}
```

### Отделённые файберы

Используйте `detach`, если окружающая область не должна ждать файбер.
[D50](decisions/06-concurrency.md#current-d50)

Пример ниже печатает три строки в таком порядке.

1. `spawned work finished`. Блок `spawn { … }` запускает файбер,
   который область ждёт перед выходом.
2. `scope exited`. Блок `detach { … }` запускает файбер отдельно.
   Область успевает выйти, пока этот файбер ждёт сигнала.
3. `detached work finished`. После выхода из области `main`
   посылает сигнал и явно ждёт ответ. Сигнатура `main` объявляет
   эффект `Detach`, потому что функция запускает отделённый файбер.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_spawn_detach_example.nv -->

```nova
module standalone.spec_spawn_detach_example

fn main() Io Detach -> () {
    ro (start_tx, start_rx) = Channel[int].new(1)
    ro (done_tx, done_rx) = Channel[int].new(1)

    supervised {
        spawn {
            println("spawned work finished")
        }
        detach {
            start_rx.recv()
            println("detached work finished")
            done_tx.send(1)
        }
    }

    println("scope exited")
    start_tx.send(1)
    done_rx.recv()
}
```

### Отмена по токену

Чтобы область можно было отменить извне, используйте
`supervised(cancel: tok) { … }`. Вызывающий код создаёт токен через
`CancelToken.new()` и сохраняет его после выхода из области. Токен может
быть привязан только к одной живой области. Если вторая живая область
пытается привязать тот же токен, рантайм вызывает панику.
[D75](decisions/06-concurrency.md#current-d75)

Чтобы запросить отмену, вызовите `tok.cancel()`. Если токен свободен,
он сохраняет запрос. Если на входе токен уже отменён, `supervised`
сразу возвращает `Cancelled` и пропускает тело. При выходе область
отвязывает токен. Вы можете привязать его снова. Отвязка сохраняет
запрос отмены. Если тело пропущено, передача владения внутри него
не выполняется. Ресурсы очищают их действующие владельцы.
[D75](decisions/06-concurrency.md#current-d75) и [D188](decisions/03-syntax.md#current-d188).

Если токен отменили во время выполнения тела, отмена действует на
точке приостановки. Повторный запрос сохраняет первый.
Вызов `tok.is_cancelled()` читает флаг без приостановки.
После `child.cancelled_by(parent)` отмена распространяется от
`parent` к `child` только в этом направлении.
[D75](decisions/06-concurrency.md#current-d75) → [D442](decisions/06-concurrency.md#current-d442)

Если вы указали `cancel:`, область с телом типа `T` имеет тип
`Outcome[T]`. При нормальном завершении область возвращает `Completed(value)`.
Если исход определила отмена по токену, область возвращает `Cancelled`
после завершения дочерних файберов и очистки.
[D75](decisions/06-concurrency.md#current-d75) → [D455](decisions/06-concurrency.md#current-d455)

В действующей [прелюдии](../std/src/prelude/concurrency.nv#L144)
реализации используют имена `Finished(value)` и `Aborted`. В D455
записано это расхождение. [Статус реализации](decisions/README.md#consolidation-pilot).

В примере дочерний файбер вызывает `token.cancel()`. Отмена
прерывает ожидание `rx.recv()`. Область выполняет `defer` и печатает
`cleanup`. Строка `assert(false)` проверяет, что после прерванного
ожидания обычное выполнение тела не продолжается. После выхода из
области `token.is_cancelled()` возвращает `true`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_supervised_cancel_example.nv -->

```nova
module standalone.spec_supervised_cancel_example

fn main() Io -> () {
    ro token = CancelToken.new()
    ro (tx, rx) = Channel[int].new(1)

    supervised(cancel: token) {
        defer { println("cleanup") }
        spawn { token.cancel() }
        rx.recv()
        assert(false)
    }

    tx.close()
    println(token.is_cancelled())
}
```

## Сроки и исходы областей

Указывайте абсолютный срок значением `Monotonic` в аргументе
`deadline:`. Указывайте срок относительно `Monotonic.now()` значением
`Duration` в аргументе `timeout:`. Указывайте каждый аргумент не более
одного раза. Любую из двух форм можно сочетать с `cancel:` в любом
порядке. Сочетать `deadline:` и `timeout:` нельзя. Область наследует
срок окружающей области и может его сократить. Если срок уже истёк,
область запрашивает отмену сразу.
[D75](decisions/06-concurrency.md#current-d75) → [D408](decisions/06-concurrency.md#current-d408)

Если у области есть токен и срок, исход определяет первый запрос
отмены. Если срок истёк первым и обработчик `on_timeout:` не
применяется, область возбуждает `Fail[TimeoutError]` после очистки. Пользовательская
ошибка имеет приоритет над отменой. Паника имеет приоритет над
пользовательской ошибкой.
[D408](decisions/06-concurrency.md#current-d408),
[D414](decisions/06-concurrency.md#current-d414),
[D455](decisions/06-concurrency.md#current-d455)

Если вы указали срок без `cancel:`, тип области совпадает с типом тела.
Обработчик `on_timeout:` получает `TimeoutError { deadline_ns i64 }` и
возвращает значение типа тела вместо `Fail[TimeoutError]`.
[D408](decisions/06-concurrency.md#current-d408) → [D449](decisions/06-concurrency.md#current-d449)

Если вы указали `cancel:` вместе со сроком, тип области —
`Outcome[T]`, где `T` — тип тела. Обработчик `on_timeout:` возвращает
`T`. Если обработчик завершился нормально, область упаковывает его
значение как результат нормального завершения, так же как значение
тела.
[D449](decisions/06-concurrency.md#current-d449) → [D455](decisions/06-concurrency.md#current-d455)

В примере область ждёт значение из пустого канала не дольше
заданного срока. Когда срок истекает, обработчик `on_timeout:`
возвращает запасное значение `0`. И тело, и обработчик возвращают
`int`, поэтому `value` имеет тип `int`. Программа печатает `0`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_supervised_timeout_example.nv -->

```nova
module standalone.spec_supervised_timeout_example

import std.time.duration

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    ro value = supervised(timeout: 20.to_millis(), on_timeout: |_err| { 0 }) {
        rx.recv() ?? -1
    }
    tx.close()
    println(value)
}
```

## Параллельные циклы

Если тело `parallel for` даёт значение типа `T`, цикл собирает
`[]T` в порядке завершения итераций. Если тело имеет тип `()`,
цикл выполняет действия и возвращает `()`. При эскалации отказа
сбор результата прерывается по правилам области.
[D71](decisions/06-concurrency.md#current-d71) → [D414](decisions/06-concurrency.md#current-d414)

Тело цикла вычисляет квадрат каждого числа от `1` до `3`.
Цикл возвращает `[]int`. Затем обычный `for` суммирует квадраты.
Пример печатает число результатов `3` и сумму `14`, которая
не зависит от порядка их завершения.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_parallel_for_example.nv -->

```nova
module standalone.spec_parallel_for_example

fn main() Io -> () {
    ro squares = parallel for n in 1..4 {
        n * n
    }

    mut sum = 0
    for value in squares {
        sum += value
    }
    println(squares.len())
    println(sum)
}
```

Если последняя операция `supervised` даёт значение,
она вычисляется после присоединения детей. Последняя операция типа
`()` выполняется до присоединения. Это правило применяется и к
`parallel for`.
[Проверка порядка](../spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv).

Приостановка файбера позволяет рантайму выполнять другие файберы.
[D14](decisions/06-concurrency.md#current-d14)

## Границы файберов

Проверка захватов действует в `spawn`, `parallel for` и `detach`.
Файбер может читать неизменяемое представление. Для изменяемого
захвата требуется тип, который допускает безопасную мутацию через
несколько ссылок. Изменяемый скаляр сам по себе этому требованию не
соответствует. Для совместно используемого изменяемого типа компилятор
должен проверить, что все операции изменения атомарны или защищены.
Строки эффектов функций выражают требования безопасности на границах
вызовов.
[D415](decisions/06-concurrency.md#current-d415) → [D446](decisions/06-concurrency.md#current-d446) → [D493](decisions/04-effects.md#current-d493)

Oracle пока принимает `#share` как ручательство автора. Переход к
проверяемому свойству требует изменений в компиляторе.
[Статус реализации](decisions/README.md#consolidation-pilot)

Проверка учитывает содержимое замыканий и значений, которые их
содержат. Если замыкание захватывает изменяемое состояние без
синхронизации, оно принадлежит одному файберу. Правило действует и
когда замыкание передают косвенно, например через поле записи.
Обработчик, который может исполняться в дочернем файбере, подчиняется
тем же ограничениям на захват.
[D415](decisions/06-concurrency.md#current-d415) → [D441](decisions/06-concurrency.md#current-d441)

Чтобы передать ребёнку отслеживаемое владение в точке запуска,
используйте `spawn consume` или `detach consume`. После передачи
использование исходной привязки — ошибка. Форма с `=` также допускает
независимый снимок значения. В этом случае ребёнок получает снимок
в точке запуска, а источник остаётся доступен. Если копия даёт доступ
к общему изменяемому состоянию, в том числе через поле, компилятор
отклоняет такой источник.
[D415](decisions/06-concurrency.md#current-d415) → [D503](decisions/06-concurrency.md#current-d503)

В примере `spawn consume job { … }` передаёт дочернему файберу
владение `job`. Метод `finish()` объявляет получатель `consume`
и потребляет ресурс. Программа печатает идентификатор `7`.
После передачи исходная привязка `job` недоступна.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_spawn_consume_example.nv -->

```nova
module standalone.spec_spawn_consume_example

type Job consume { id int }

fn Job consume @finish() Io -> () {
    println(@id)
}

fn main() Io -> () {
    consume job = Job { id: 7 }
    supervised {
        spawn consume job {
            job.finish()
        }
    }
}
```

Очистка области следует [правилам рантайма](runtime.ru.md). [D188](decisions/03-syntax.md#current-d188) → [D314](decisions/03-syntax.md#current-d314)

## Доставка отмены и очистка

Прямое тело `supervised` исполняется в вызывающем файбере. Отмена
действует и на это тело, и на зарегистрированные дочерние файберы.
[D439](decisions/06-concurrency.md#current-d439) → [D442](decisions/06-concurrency.md#current-d442).
[D408](decisions/06-concurrency.md#current-d408) → [D442](decisions/06-concurrency.md#current-d442)

Область сохраняет запрос отмены до завершения. Если работа стоит в
очереди и отменена до запуска, она не исполняется. Если у запущенной
операции есть протокол отмены, рантайм применяет этот протокол. Если
работу нельзя прервать, операция ждёт завершения и сохраняет ресурсы,
которые ещё использует бэкенд. Операция может освободить ожидающий
файбер раньше, если оставшаяся работа независимо владеет всеми
ресурсами и операция отбрасывает поздний результат.
[D442](decisions/06-concurrency.md#current-d442) → [D501](decisions/06-concurrency.md#current-d501)

Если отмена прервала ожидание, каждый слой выполняет собственную
очистку и возвращает результат по своему контракту. Кадр-владелец
(тело `supervised`, `spawn` или `detach`) доставляет внутренний
`CANCEL` после вызова, которым вошёл в ожидание. Обычное выполнение
этого кадра на этом заканчивается. Защита `Cleanup[E]` сохраняется.
Отмена не откатывает внешние эффекты. Срок задаёт момент запроса.
Очистка и завершение непрерываемой работы могут занять больше времени.
Если компилятор докажет, что путь в области с явным или унаследованным
сроком нельзя прервать, он выдаёт предупреждение.
[D442](decisions/06-concurrency.md#current-d442),
[D501](decisions/06-concurrency.md#current-d501),
[D188](decisions/03-syntax.md#current-d188)
