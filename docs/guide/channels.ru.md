# Каналы и `select` в Nova

[English](channels.md) | **Русский**

Создайте канал с буфером на одно целое число. Отправьте `7`
через конец записи и получите его через конец чтения.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_basic_example.nv -->

```nova
module standalone.spec_channel_basic_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    assert(tx.send(7))
    tx.close()

    match rx.recv() {
        Some(value) => { println(value) }
        None => { assert(false) }
    }
    assert(rx.recv().is_none())
}
```

Программа печатает `7`. `Channel[int].new(1)` возвращает конец
записи `tx` и конец чтения `rx`. После закрытия записи буфер
остаётся доступен для чтения. Когда он опустеет, `recv()` вернёт
`None`.
[D79](../../spec/decisions/06-concurrency.md#current-d79) ·
[D91](../../spec/decisions/06-concurrency.md#current-d91)

В примерах на этой странице используется встроенный `Channel[T]`
из D91. Типы его концов — `ChanWriter[T]` и `ChanReader[T]`.
Модуль `std.concurrency.nvchan` предоставляет отдельный API
с типами `Chan[T]`, `ChanTx[T]` и `ChanRx[T]`.

## Ёмкость буфера и операции без ожидания

`send(value)` ждёт места в полном буфере, а `recv()` ждёт данных
в пустом открытом канале. Используйте `try_send(value)` и
`try_recv()`, если текущий файбер должен продолжить работу сразу.
Ёмкость канала должна быть положительной.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_buffer_example.nv -->

```nova
module standalone.spec_channel_buffer_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(2)
    assert(rx.capacity() == 2)
    assert(rx.try_recv().is_none())
    assert(!rx.is_closed())
    assert(tx.try_send(10))
    assert(tx.try_send(20))
    assert(rx.len() == 2)
    assert(!tx.try_send(30))

    tx.close()
    tx.close()
    assert(!tx.send(30))
    assert((rx.recv() ?? -1) == 10)
    assert((rx.recv() ?? -1) == 20)
    assert(rx.try_recv().is_none())
    assert(rx.is_closed())
    assert(rx.recv().is_none())
    println("drained")
}
```

Программа печатает `drained`. Третий вызов `try_send` возвращает
`false`, потому что буфер полон. После закрытия `send` тоже
возвращает `false`. Получатель читает `10` и `20` в порядке
отправки. При пустом буфере `try_recv()` возвращает `None`
и в открытом, и в закрытом канале. Эти состояния различает
`rx.is_closed()`.

## Два конца записи одного канала

Вызовите `tx.share()`, чтобы открыть второй конец записи в тот же
буфер. Каждый отправитель закрывает свой конец после работы.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_fan_in_example.nv -->

```nova
module standalone.spec_channel_fan_in_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(2)
    ro other = tx.share()

    assert(tx.send(10))
    tx.close()
    assert(!rx.is_closed())
    assert(other.send(20))
    other.close()

    while Some(value) = rx.recv() {
        println(value)
    }
}
```

Программа печатает `10` и `20`. После закрытия первого конца
второй ещё может отправлять значения. Когда закрыты оба конца,
цикл дочитывает буфер и завершается.
[D91](../../spec/decisions/06-concurrency.md#current-d91)

## Чтение через `select`

Используйте `select`, чтобы ждать готовности одной из нескольких
операций. После `=` укажите конец чтения. Ветка `Some(value)`
получает значение, а `None` срабатывает на закрытом канале
с пустым буфером.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_example.nv -->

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

Программа печатает `true`, `7`, затем `closed`.
Ветка `_ = rx` подходит для обоих результатов чтения.
[D94](../../spec/decisions/06-concurrency.md#current-d94) ·
[D414](../../spec/decisions/06-concurrency.md#current-d414)

### Продолжить сразу, если ни одна операция не готова

Добавьте ветку `_ => { ... }` для случая, когда ни одна операция
не готова.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_default_example.nv -->

```nova
module standalone.spec_channel_default_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    select {
        Some(_) = rx => { assert(false) }
        _ => { println("no data") }
    }

    assert(tx.send(7))
    select {
        Some(value) = rx => { println(value) }
        _ => { assert(false) }
    }
    tx.close()
}
```

Первый `select` печатает `no data`, потому что буфер пуст.
После отправки готовая ветка чтения печатает `7`.

### Отправка и условие готовности ветки

Запишите `tx.send(value) => { ... }`, чтобы отправить значение,
когда в буфере есть место. Условие `if` перед стрелкой определяет,
может ли `select` выбрать ветку.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_send_guard_example.nv -->

```nova
module standalone.spec_channel_send_guard_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    select {
        tx.send(77) => { println("sent") }
        _ => { assert(false) }
    }

    ro enabled = false
    select {
        Some(_) = rx if enabled => { assert(false) }
        _ => { println("skipped") }
    }

    tx.close()
    println(rx.recv() ?? -1)
}
```

Программа печатает `sent`, `skipped`, затем `77`. При ложном
условии значение остаётся в буфере до последнего вызова `recv()`.

### Ждать данные или таймер

Создайте конец чтения таймера с помощью
`ChanReader.close_after(duration)` и добавьте его ветку в тот же
`select`, где ждёте данные.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_timeout_example.nv -->

```nova
module standalone.spec_channel_timeout_example

import std.time.duration

fn main() Io -> () {
    supervised {
        spawn {
            ro (tx, rx) = Channel[int].new(1)
            tx.send(99)
            ro deadline = ChanReader.close_after(200.to_millis())
            select {
                Some(value) = rx => { println(value) }
                Some(_) = deadline => { assert(false) }
            }

            ro next_deadline = ChanReader.close_after(10.to_millis())
            select {
                Some(_) = rx => { assert(false) }
                Some(_) = next_deadline => { println("timeout") }
            }
            tx.close()
        }
    }
}
```

У первого `select` в буфере уже есть значение, поэтому он печатает
`99`. Второй начинает ждать с пустым буфером и печатает `timeout`
при срабатывании таймера. [Время и длительности](time.ru.md)

### Отменить ожидание данных

Передайте токен в `supervised(cancel: token)` и отмените его из
дочернего файбера. Оставьте конец записи открытым, чтобы канал
продолжал ждать данные.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_cancel_example.nv -->

```nova
module standalone.spec_channel_cancel_example

fn main() Io -> () {
    ro token = CancelToken.new()
    ro (tx, rx) = Channel[int].new(1)

    supervised(cancel: token) {
        defer { println("cleanup") }
        spawn { token.cancel() }
        select {
            Some(_) = rx => { assert(false) }
        }
        assert(false)
    }

    tx.close()
    println(token.is_cancelled())
}
```

Программа печатает `cleanup`, затем `true`. Отмена прерывает
ожидание и запускает отложенную очистку области.
[D75](../../spec/decisions/06-concurrency.md#current-d75) ·
[Структурная конкурентность](structured-concurrency.ru.md)

## `select` с `Chan[T]`

Используйте `Chan[T]` из `std.concurrency.nvchan` в обычном
`select`. Создайте канал, отправьте `7` и прочитайте его в ветке
приёма.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_nvchan_select_example.nv -->

```nova
module standalone.spec_nvchan_select_example

import std.concurrency.nvchan.{Chan}

fn main() Io -> () {
    ro channel = Chan[int].new(1)
    assert(channel.tx.send(7))
    select {
        Some(value) = channel.rx => { println(value) }
        _ => { assert(false) }
    }
    channel.tx.close()
}
```

Программа печатает `7`. Все канальные ветки одного `select`
должны использовать один API. Смешение `ChanRx` или `ChanTx`
с концами встроенного `Channel` вызывает `E_SELECT_CHANNEL_FAMILIES`.
Используйте `select` как оператор. В позиции значения компилятор
выдаёт `E_SELECT_VALUE`.

Компилятор определяет семейство по объявлению типа конца канала и
раскрывает прозрачные псевдонимы. Чужой одноимённый тип не подходит.
Аргумент `T` может оставаться параметром обобщённого типа.
[Правила выбора ветки](../../spec/concurrency.ru.md#каналы-и-select)
