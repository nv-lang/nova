---
source_rev: 07df7d2c9
source_date: 2026-08-02
---

# Типы-значения против ссылочных типов в Nova

[English](value-vs-reference.md) | **Русский**

## Копия значения и ссылка на запись

Используйте `type X value { … }`, если присваивание должно создавать
независимое значение. Объявление `type X { … }` с фигурными скобками
без `value` задаёт запись со ссылочной семантикой.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_value_reference_example.nv -->

```nova
module standalone.spec_value_reference_example

type ValueCounter value { count int }
type SharedCounter { count int }

fn main() Io -> () {
    mut value = ValueCounter { count: 1 }
    mut copy = value
    copy.count = 2
    println("value: ${value.count} ${copy.count}")

    mut record = SharedCounter { count: 1 }
    mut second = record
    second.count = 2
    println("record: ${record.count} ${second.count}")
}
```

Программа печатает `value: 1 2` и `record: 2 2`. Присваивание
`mut copy = value` копирует значение, поэтому изменение `copy.count`
не меняет `value.count`. Привязка `second` указывает на ту же запись,
что и `record`. Изменение поля видно через обе привязки.

## Другие формы значений

Именованные кортежи, например `type Point(x int, y int)`, имеют
семантику значений. Создавайте такой кортеж вызовом `Point(2, 3)`
и обращайтесь к полям как `p.x` и `p.y`. Позиционные кортежи
имеют поля `.0`, `.1` и так далее. В проверенной версии Oracle
есть ограничение на сборку их конструкторов.
[Создание значений и примеры](../../spec/syntax.ru.md#создание-значений)

Семантика значения описывает, что увидит программа после копирования.
Представление и способ передачи в вызове определяют отдельные правила.
Если вам нужно понять, когда Nova использует стек, копию или
указатель, см. [семантику рантайма](../../spec/runtime.ru.md#размещение-и-передача-значений).
Если ссылку передают другому файберу, действуют
[правила захватов](../../spec/concurrency.ru.md#границы-файберов).
