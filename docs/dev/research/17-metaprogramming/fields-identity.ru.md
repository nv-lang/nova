# Передача Fields[Task] между пакетами

Контроль для [проекта библиотечного семейства](fields-family.ru.md). Windows, Oracle `fc68d9c11`, Clang. Использованы обыкновенные обобщённые записи с фиксированным составом полей. Компилятор пока не выводит поля из модели. Поэтому здесь проверены совместимость типов, импорт, линковка и прямой отказ доступа к закрытому полю. Это не доказательство работы автоматической проекции.

## Повтор

Создайте пять соседних пакетов версии `0.1.0`. Для каждого задайте имя пакета по имени каталога и `src = "src"` в секции `[lib]`. Объявите локальные зависимости через `path = "../имя_пакета"`. В `demo` добавьте `[[bin]]` с именем `demo` и путём `src/demo.nv`.

| Пакет | Зависимости |
|---|---|
| domain | нет |
| columns | нет |
| producer | columns, domain |
| reader | columns, domain |
| demo | columns, domain, producer, reader |

### domain/src/domain.nv

```nova
module domain

export type Task {
    title str,
    #serde(rename = "canReturn")
    can_return bool
}

export type Note {
    title str,
    priority int
}

export type Secret priv {
    token str
}
```

### columns/src/columns.nv

```nova
module columns

export type RowField[O, V] {
    source str,
    wire str
}

export type Fields[T] {
    title RowField[T, str],
    can_return RowField[T, bool]
}

export fn[T] fields() -> Fields[T] => {
    title: { source: "title", wire: "title" },
    can_return: { source: "can_return", wire: "canReturn" }
}

export type Mirror[T] {
    title RowField[T, str],
    can_return RowField[T, bool]
}
```

### producer/src/producer.nv

```nova
module producer

import columns.{Fields, fields}
import domain.{Task}

export fn taskSchema() -> Fields[Task] => fields[Task]()
```

### reader/src/reader.nv

```nova
module reader

import columns.{Fields, RowField}
import domain.{Task}

export fn readSchema(value Fields[Task]) -> str => value.can_return.wire
export fn readTitle(value RowField[Task, str]) -> str => value.source
```

### demo/src/demo.nv

```nova
module demo

import producer.{taskSchema}
import reader.{readSchema, readTitle}

fn main() Io -> () {
    ro schema = taskSchema()
    println(readTitle(schema.title))
    println(readSchema(schema))
}
```

## Наблюдения

Из `demo` выполнена команда `nova build --toolchain clang src/demo.nv -o demo`. Сборка и запуск завершились с кодом 0. Вывод программы

```text
title
canReturn
```

Для каждого контроля восстановите исходные файлы и запустите `nova check src/demo.nv` с одной заменой.

| Изменение | Результат |
|---|---|
| В reader импортировать `Fields as Shape` и заменить `Fields[Task]` на `Shape[Task]` | Код 0 |
| В reader импортировать `Task as Work` и использовать `Work` в обеих сигнатурах | Код 0 |
| В demo импортировать `columns.{fields}`, `domain.{Note}` и вызвать `readSchema(fields[Note]())` | Код 1, E7301 |
| В demo вызвать `readTitle(schema.can_return)` | Код 1, E7301 |
| В demo импортировать `domain.{Secret}` и добавить `fn forbidden(value Secret) -> str => value.token` | Код 1, E_FIELD_MODULE_PRIVATE |
| В demo импортировать `columns.{Mirror}`, `domain.{Task}` и добавить `fn forbidden(value Mirror[Task]) -> str => readSchema(value)` | Код 1, E7301 |

Псевдонимы проверены по отдельности только командой `check`. Положительная сборка с линковкой проверена с исходными именами. В отрицательных тестах по владельцу и типу заменялся последний вызов `println`. В проверках доступа и семейства добавлялась отдельная функция.

## Аналоги для выбора границ

- [TypeScript Mapped Types](https://www.typescriptlang.org/docs/handbook/2/mapped-types.html) дают преобразование каждого свойства типа. В Nova дополнительно важна идентичность владельца при одинаковых полях.
- [Vue toRefs](https://vuejs.org/api/reactivity-utilities.html#torefs) возвращает ссылки, связанные со свойствами конкретного реактивного объекта. В NovaUI проекция описывает шаблон ещё до получения данных браузером.
- [Leptos reactive_stores](https://docs.rs/reactive_stores/latest/reactive_stores/#generated-traits) генерирует именованный набор методов доступа при помощи derive на модели. Для независимого пакета domain мы хотим обойтись без аннотации UI.
- [Zig 0.14.1, std.meta.FieldEnum](https://github.com/ziglang/zig/blob/0.14.1/lib/std/meta.zig) строит перечисление из полей типа на этапе компиляции. Для Nova предлагается ограниченная операция над записями, без общего механизма выполнения пользовательского кода при компиляции.
